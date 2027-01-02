// Simple blocking TCP networking API.
//
// Each open socket is identified by an opaque socket handle backed by a
// monotonic id. Sockets are either listeners, created by net_listen and
// consumed by net_accept, or streams, created by net_accept/net_connect and
// used by net_read/net_write.
//
// The API is blocking: net_accept waits for a connection and net_read waits
// for data. Programs handle multiple connections by spawning one actor per
// socket. This subsystem deliberately spawns no threads of its own.
//
// Connects, reads and writes have default timeouts, so that an actor
// blocked on a dead or unresponsive peer always wakes up.
//
// Open/bind failures in net_listen and net_connect throw an Error with the
// underlying OS error message. Once a socket is open, routine connection-end
// conditions in net_read/net_write/net_accept return nil, and operating on an
// already-closed socket is treated as a finished connection rather than an
// error: closing a socket from another actor while one is blocked on it is a
// normal pattern, not a bug. Passing a non-socket value or the wrong kind of
// socket (e.g. a listener to net_read or a stream to net_accept) throws an
// Error.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};
use crate::vm::Actor;
use crate::value::*;
use crate::str::Str;
use crate::host::HostResult;
use crate::*;

/// How often net_accept wakes up to check whether its listening socket has
/// been closed. This bounds how quickly a blocked accept notices a net_close
const ACCEPT_POLL_MS: u64 = 20;

/// Time budget for net_connect, across all addresses a host resolves to
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a write may wait on a peer that is not reading before we give
/// up on the connection. Longer than the read timeout, since a timed out
/// write ends the connection and should ride out brief network outages
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Default read timeout, so that an actor blocked on a dead peer still wakes
/// up. A timed out read returns 0 and leaves the connection open
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// A stream that no call has touched for this long, and that no call is
/// blocked on, is assumed to have been leaked, e.g. by an actor that died
/// before closing it. Live readers wake up every READ_TIMEOUT, so a stream
/// in use is touched far more often than this
const REAP_AFTER: Duration = Duration::from_secs(60 * 60);

/// Minimum time between two sweeps of the socket table for leaked streams
const REAP_INTERVAL: Duration = Duration::from_secs(60);

/// An open socket, either listening or connected.
///
/// Handles are held behind an Arc so a blocking operation can clone the handle,
/// release the socket table lock, and then block without holding it. That keeps
/// one blocked socket from stalling operations on other sockets, and lets
/// net_close shut a stream down to wake an actor blocked in net_read
enum Socket
{
    Listener {
        listener: Arc<TcpListener>,
        local_addr: String,
    },

    // Addresses are captured when the socket is created. Asking the OS for
    // them later fails once the peer resets, which is when a program most
    // wants them for a log line
    Stream {
        stream: Arc<TcpStream>,
        peer_addr: String,
        local_addr: String,

        // When a call last used this stream, and how many calls are
        // currently blocked on it. Used to reap leaked streams
        last_used: Instant,
        in_flight: usize,
    },
}

impl Socket
{
    /// Wrap a connected stream, with the addresses it was created with
    fn from_stream(stream: TcpStream, peer_addr: String, local_addr: String) -> Self
    {
        Socket::Stream {
            stream: Arc::new(stream),
            peer_addr,
            local_addr,
            last_used: Instant::now(),
            in_flight: 0,
        }
    }
}

/// Global table of open sockets.
///
/// Sockets are shared between actors: one actor accepts and hands the socket
/// id to another that handles the connection, so the table cannot live on the
/// actor. Keeping it separate from the VM lock also avoids serializing socket
/// operations against unrelated VM activity
struct NetState
{
    // Next socket id to assign. Starts at 1 so that 0 is never a valid id
    next_id: u64,

    // Map of open sockets by id
    sockets: HashMap<u64, Socket>,

    // When the table was last swept for leaked streams
    last_reap: Instant,
}

impl Default for NetState
{
    fn default() -> Self
    {
        Self {
            next_id: 1,
            sockets: HashMap::new(),
            last_reap: Instant::now(),
        }
    }
}

impl NetState
{
    /// Remove streams that have sat unused for REAP_AFTER with no call
    /// blocked on them, returning their handles so the caller can shut them
    /// down. Listeners are never reaped: a program leaks few of them, and
    /// silently closing one would stop a server from accepting
    fn reap_stale(&mut self, now: Instant) -> Vec<Arc<TcpStream>>
    {
        self.last_reap = now;

        let stale: Vec<u64> = self.sockets.iter().filter_map(|(id, socket)| {
            match socket {
                Socket::Stream { last_used, in_flight: 0, .. }
                    if now.saturating_duration_since(*last_used) >= REAP_AFTER => Some(*id),
                _ => None,
            }
        }).collect();

        stale.iter().filter_map(|id| {
            match self.sockets.remove(id) {
                Some(Socket::Stream { stream, .. }) => Some(stream),
                _ => None,
            }
        }).collect()
    }
}

/// Get a handle on the global socket table, initializing it on first use
fn net_state() -> &'static Mutex<NetState>
{
    static NET_STATE: OnceLock<Mutex<NetState>> = OnceLock::new();
    NET_STATE.get_or_init(|| Mutex::new(NetState::default()))
}

/// Insert a socket into the table and return its freshly assigned id.
/// This is also where leaked streams get reaped, since that matters most
/// when new sockets keep being opened
fn add_socket(socket: Socket) -> u64
{
    let (id, stale) = {
        let mut state = net_state().lock().unwrap();
        let id = state.next_id;
        state.next_id += 1;
        state.sockets.insert(id, socket);

        let now = Instant::now();
        let stale = if now.saturating_duration_since(state.last_reap) >= REAP_INTERVAL {
            state.reap_stale(now)
        } else {
            Vec::new()
        };

        (id, stale)
    };

    // Shutting down tells the peer the connection is over
    for stream in stale {
        let _ = stream.shutdown(Shutdown::Both);
    }

    id
}

/// Extract the socket id from either a TCP listener or TCP stream handle
fn to_socket_id(val: Value) -> Option<u64>
{
    val.to_handle_id(HandleKind::TCPListener)
        .or_else(|| val.to_handle_id(HandleKind::TCPStream))
}

/// Look up a listening socket, cloning out its handle.
/// Returns None if the id is unknown or refers to a stream
fn get_listener(socket_id: u64) -> Option<Arc<TcpListener>>
{
    let state = net_state().lock().unwrap();
    match state.sockets.get(&socket_id) {
        Some(Socket::Listener { listener, .. }) => Some(listener.clone()),
        _ => None,
    }
}

/// Look up a connected stream, cloning out its handle, and mark it as used.
/// Returns None if the id is unknown or refers to a listening socket
fn get_stream(socket_id: u64) -> Option<Arc<TcpStream>>
{
    let mut state = net_state().lock().unwrap();
    match state.sockets.get_mut(&socket_id) {
        Some(Socket::Stream { stream, last_used, .. }) => {
            *last_used = Instant::now();
            Some(stream.clone())
        }
        _ => None,
    }
}

// This is a guard struct which serves to decrement the in-flight count
// when a blocking call on a socket terminates
struct InFlight
{
    socket_id: u64,
}

impl Drop for InFlight
{
    fn drop(&mut self)
    {
        // Avoid panicking while dropping if the lock was poisoned
        if let Ok(mut state) = net_state().lock() {
            if let Some(Socket::Stream { last_used, in_flight, .. }) = state.sockets.get_mut(&self.socket_id) {
                *in_flight -= 1;
                *last_used = Instant::now();
            }
        }
    }
}

/// Look up a connected stream for a call that may block on it
fn begin_blocking(socket_id: u64) -> Option<(Arc<TcpStream>, InFlight)>
{
    let mut state = net_state().lock().unwrap();
    match state.sockets.get_mut(&socket_id) {
        Some(Socket::Stream { stream, last_used, in_flight, .. }) => {
            *last_used = Instant::now();
            *in_flight += 1;
            Some((stream.clone(), InFlight { socket_id }))
        }
        _ => None,
    }
}

/// Whether a listening socket with this id is still open.
/// net_accept polls this so it can bail out once net_close removes the socket
fn listener_present(socket_id: u64) -> bool
{
    let state = net_state().lock().unwrap();
    matches!(state.sockets.get(&socket_id), Some(Socket::Listener { .. }))
}

/// Configure a freshly connected or accepted stream.
/// Nagle's algorithm is disabled because net_write already sends a whole
/// message at once, and delaying small messages only adds latency
fn setup_stream(stream: &TcpStream) -> bool
{
    stream.set_nodelay(true).is_ok() &&
    stream.set_read_timeout(Some(READ_TIMEOUT)).is_ok() &&
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_ok()
}

/// Whether a run of len bytes starting at start fits in a byte array
fn run_in_bounds(start: usize, len: usize, num_bytes: usize) -> bool
{
    match start.checked_add(len) {
        Some(end) => end <= num_bytes,
        None => false,
    }
}

/// Allocate a Plush string for an address looked up in the socket table
fn addr_str(actor: &mut Actor, addr: Option<String>) -> HostResult
{
    let addr = match addr {
        Some(addr) => addr,
        None => return Value::NIL.into(),
    };

    actor.gc_check(Str::alloc_size(addr.len()), &mut []);
    Str::new(&addr, &mut actor.alloc).into()
}

/// Open a listening socket bound to the given address, e.g. "127.0.0.1:8080".
/// Returns a socket handle, or throws an Error if the address could not be bound
/// $net_listen(addr)
pub fn net_listen(_actor: &mut Actor, addr: Value) -> HostResult
{
    let addr = unwrap_str!(addr);

    let listener = match TcpListener::bind(addr) {
        Ok(listener) => listener,
        Err(e) => error!("failed to bind '{}': {}", addr, e),
    };

    // The listener is non-blocking so that net_accept can poll it and stay
    // cancelable. net_accept sets each accepted stream back to blocking
    if let Err(e) = listener.set_nonblocking(true) {
        error!("failed to configure listener '{}': {}", addr, e);
    }

    // Read the bound address back, so that binding port 0 and then asking
    // $net_local_addr reports the port the OS picked
    let local_addr = match listener.local_addr() {
        Ok(addr) => addr.to_string(),
        Err(e) => error!("failed to read local address for '{}': {}", addr, e),
    };

    let id = add_socket(Socket::Listener {
        listener: Arc::new(listener),
        local_addr,
    });

    Value::handle(HandleKind::TCPListener, id).into()
}

/// Connect to a remote address, e.g. "example.com:80".
/// Returns a socket handle, or throws an Error if the connection could not be
/// established within CONNECT_TIMEOUT
/// $net_connect(addr)
pub fn net_connect(_actor: &mut Actor, addr: Value) -> HostResult
{
    let addr = unwrap_str!(addr);

    // Name resolution has no timeout in std, it is bounded by the system
    // resolver's own settings
    let addrs = match addr.to_socket_addrs() {
        Ok(addrs) => addrs,
        Err(e) => error!("failed to resolve '{}': {}", addr, e),
    };

    // Try each resolved address in turn, sharing one deadline
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut stream = None;
    let mut last_err = None;
    for sock_addr in addrs {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            last_err = Some(std::io::Error::new(ErrorKind::TimedOut, "connection timed out"));
            break;
        }

        match TcpStream::connect_timeout(&sock_addr, remaining) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }

    let stream = match stream {
        Some(stream) => stream,
        None => match last_err {
            Some(e) => error!("failed to connect to '{}': {}", addr, e),
            None => error!("failed to connect to '{}': no addresses resolved", addr),
        },
    };

    if !setup_stream(&stream) {
        error!("failed to configure connection to '{}'", addr);
    }

    let peer_addr = match stream.peer_addr() {
        Ok(addr) => addr.to_string(),
        Err(e) => error!("failed to read peer address for '{}': {}", addr, e),
    };

    let local_addr = match stream.local_addr() {
        Ok(addr) => addr.to_string(),
        Err(_) => String::new(),
    };

    let id = add_socket(Socket::from_stream(stream, peer_addr, local_addr));

    Value::handle(HandleKind::TCPStream, id).into()
}

/// Block until a connection arrives on a listening socket.
/// Returns a socket handle for the new connection, or nil if the listening
/// socket was closed or the accept failed
/// $net_accept(socket)
pub fn net_accept(_actor: &mut Actor, socket_id: Value) -> HostResult
{
    let listen_id = unwrap_handle!(socket_id, HandleKind::TCPListener);

    let listener = match get_listener(listen_id) {
        Some(listener) => listener,
        None => return Value::NIL.into(),
    };

    // There is no portable way to interrupt a blocking accept, so the listener
    // is non-blocking and we poll it. Between attempts we check whether the
    // listening socket has been closed, which lets another actor cancel this
    // accept. The table lock is never held while we wait
    let (stream, peer_addr) = loop {
        match listener.accept() {
            Ok(conn) => break conn,

            Err(ref e) if e.kind() == ErrorKind::WouldBlock => {
                if !listener_present(listen_id) {
                    return Value::NIL.into();
                }
                sleep(Duration::from_millis(ACCEPT_POLL_MS));
            }

            Err(_) => return Value::NIL.into(),
        }
    };

    // The accepted stream inherits the listener's non-blocking flag on some
    // platforms, so force it back to blocking
    if stream.set_nonblocking(false).is_err() || !setup_stream(&stream) {
        return Value::NIL.into();
    }

    let local_addr = match stream.local_addr() {
        Ok(addr) => addr.to_string(),
        Err(_) => String::new(),
    };

    let id = add_socket(Socket::from_stream(stream, peer_addr.to_string(), local_addr));

    Value::handle(HandleKind::TCPStream, id).into()
}

/// Get the address of the peer on a connected socket, as a string.
/// Returns nil if the socket is closed
/// $net_peer_addr(socket)
pub fn net_peer_addr(actor: &mut Actor, socket_id: Value) -> HostResult
{
    let socket_id = unwrap_handle!(socket_id, HandleKind::TCPStream);

    let addr = {
        let state = net_state().lock().unwrap();
        match state.sockets.get(&socket_id) {
            Some(Socket::Stream { peer_addr, .. }) => Some(peer_addr.clone()),
            _ => None,
        }
    };

    addr_str(actor, addr)
}

/// Get the local address a socket is bound to, as a string. Binding a
/// listener to port 0 and then asking for this reports the port assigned
/// by the OS. Returns nil if the socket is closed
/// $net_local_addr(socket)
pub fn net_local_addr(actor: &mut Actor, socket_id: Value) -> HostResult
{
    let socket_id = match to_socket_id(socket_id) {
        Some(id) => id,
        None => error!("expected TCP socket handle but got {:?}", socket_id),
    };

    let addr = {
        let state = net_state().lock().unwrap();
        match state.sockets.get(&socket_id) {
            Some(Socket::Listener { local_addr, .. }) => Some(local_addr.clone()),
            Some(Socket::Stream { local_addr, .. }) => Some(local_addr.clone()),
            None => None,
        }
    };

    addr_str(actor, addr)
}

/// Read up to max_len bytes from a socket into a byte array at index start,
/// blocking until data is available or the read timeout elapses. Returns the
/// number of bytes read, 0 if the read timed out, or nil once the connection
/// is over
/// $net_read(socket, byte_array, start, max_len)
pub fn net_read(actor: &mut Actor, socket_id: Value, buf: Value, start: Value, max_len: Value) -> HostResult
{
    let socket_id = unwrap_handle!(socket_id, HandleKind::TCPStream);
    let buf = unwrap_ba!(buf);
    let start = unwrap_usize!(start);
    let max_len = unwrap_usize!(max_len);

    // A zero-length read returns immediately, which is never useful
    if max_len == 0 {
        error!("net_read called with a max_len of 0");
    }

    if !run_in_bounds(start, max_len, buf.num_bytes()) {
        error!(
            "net_read asked for {} bytes at index {} of a byte array of {} bytes",
            max_len,
            start,
            buf.num_bytes()
        );
    }

    // The guard has to stay bound until the read is done
    let (stream, _in_flight) = match begin_blocking(socket_id) {
        Some(pair) => pair,
        // Another actor may have closed this socket, which is not an error
        None => return Value::NIL.into(),
    };

    // Read straight into the heap. Only this actor's own thread collects, and
    // it is blocked here for the duration, so nothing can move these bytes
    let slice: &mut [u8] = unsafe { buf.get_slice_mut(start, max_len) };

    // Read/Write are implemented for &TcpStream, so a shared handle suffices
    match (&*stream).read(slice) {
        // Ok(0) is the peer closing the connection, since max_len > 0
        Ok(0) => Value::NIL.into(),
        Ok(num_read) => actor.int64(num_read as i64).into(),

        // A read timeout is WouldBlock on Unix and TimedOut on Windows.
        // No data arrived, but the connection may still be alive
        Err(ref e) if e.kind() == ErrorKind::WouldBlock
                   || e.kind() == ErrorKind::TimedOut => actor.int64(0).into(),

        // A reset connection is over, same as an orderly close
        Err(_) => Value::NIL.into(),
    }
}

/// Write len bytes of a byte array, starting at index start, to a socket,
/// blocking until all of it has been written. Returns len, or nil if the
/// connection is over. There are no partial writes, so callers never have to
/// retry a remainder the way POSIX write() asks them to
/// $net_write(socket_id, byte_array, start, len)
pub fn net_write(actor: &mut Actor, socket_id: Value, buf: Value, start: Value, len: Value) -> HostResult
{
    let socket_id = unwrap_handle!(socket_id, HandleKind::TCPStream);
    let buf = unwrap_ba!(buf);
    let start = unwrap_usize!(start);
    let len = unwrap_usize!(len);

    if !run_in_bounds(start, len, buf.num_bytes()) {
        error!(
            "net_write asked for {} bytes at index {} of a byte array of {} bytes",
            len,
            start,
            buf.num_bytes()
        );
    }

    // The guard has to stay bound until the write is done
    let (stream, _in_flight) = match begin_blocking(socket_id) {
        Some(pair) => pair,
        None => return Value::NIL.into(),
    };

    let slice: &[u8] = unsafe { buf.get_slice(start, len) };

    // write_all reports a socket that stopped accepting bytes as WriteZero,
    // so a short write can only reach us as an error
    match (&*stream).write_all(slice) {
        Ok(()) => actor.int64(len as i64).into(),

        // A timed out write may have sent part of the message, so the stream
        // can no longer be trusted. Shutting it down also ends reads from
        // another actor. A timeout is WouldBlock on Unix, TimedOut on Windows
        Err(ref e) if e.kind() == ErrorKind::WouldBlock
                   || e.kind() == ErrorKind::TimedOut => {
            let _ = stream.shutdown(Shutdown::Both);
            Value::NIL.into()
        }

        Err(_) => Value::NIL.into(),
    }
}

/// Shut down the writing half of a connection, sending the peer an EOF while
/// this end stays able to read. This is how to end a request that the peer
/// reads to EOF without giving up the response
/// $net_shutdown_write(socket_id)
pub fn net_shutdown_write(_actor: &mut Actor, socket_id: Value) -> HostResult
{
    let socket_id = unwrap_handle!(socket_id, HandleKind::TCPStream);

    let stream = match get_stream(socket_id) {
        Some(stream) => stream,
        None => return Value::NIL.into(),
    };

    // Unlike net_close, the socket stays in the table, so reads keep working
    let _ = stream.shutdown(Shutdown::Write);

    Value::NIL.into()
}

/// Close a socket. Closing a listening socket cancels an actor blocked in
/// net_accept, and closing a connection wakes one blocked in net_read.
/// Closing an already closed socket does nothing
/// $net_close(socket)
pub fn net_close(_actor: &mut Actor, socket_id: Value) -> HostResult
{
    let socket_id = match to_socket_id(socket_id) {
        Some(id) => id,
        None => error!("expected TCP socket handle but got {:?}", socket_id),
    };
    let socket = net_state().lock().unwrap().sockets.remove(&socket_id);

    // Shut the stream down after releasing the table lock, so that an actor
    // blocked in net_read wakes up without contending for it
    if let Some(Socket::Stream { stream, .. }) = socket {
        let _ = stream.shutdown(Shutdown::Both);
    }

    Value::NIL.into()
}

/// Set the read timeout on a connected socket, in seconds, replacing the
/// READ_TIMEOUT default. A timeout of nil clears it, making subsequent
/// reads block indefinitely. The write timeout is not affected
/// $net_set_timeout(socket, secs)
pub fn net_set_timeout(_actor: &mut Actor, socket_id: Value, secs: Value) -> HostResult
{
    let socket_id = unwrap_handle!(socket_id, HandleKind::TCPStream);

    // Nil means no timeout. Zero is rejected rather than meaning the same,
    // since a computed timeout that reaches 0 should not block forever.
    let timeout = if secs.is_nil() {
        None
    } else {
        if !secs.is_num() {
            error!("net_set_timeout expects a number of seconds or nil");
        }

        let secs = secs.num_as_f64();
        match Duration::try_from_secs_f64(secs) {
            Ok(d) if !d.is_zero() => Some(d),
            _ => error!("invalid timeout: {} seconds, must be positive", secs),
        }
    };

    let stream = match get_stream(socket_id) {
        Some(stream) => stream,
        None => return Value::NIL.into(),
    };

    // This can fail on a connection the peer already reset, which the next
    // read reports as nil, so the failure is not an error here
    let _ = stream.set_read_timeout(timeout);

    Value::NIL.into()
}

#[cfg(test)]
mod tests
{
    use super::*;

    // Put one socket of each kind in the table, so that lookups have
    // something to tell apart. The ids are whatever the global table hands
    // out, since these tests run alongside each other
    fn test_sockets() -> (u64, u64)
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        // Connecting without accepting leaves the connection in the accept
        // queue, which is all these tests need
        let stream = TcpStream::connect(addr).unwrap();

        let listen_id = add_socket(Socket::Listener {
            listener: Arc::new(listener),
            local_addr: addr.to_string(),
        });

        let stream_id = add_socket(test_stream(stream));

        (listen_id, stream_id)
    }

    fn test_stream(stream: TcpStream) -> Socket
    {
        let peer_addr = stream.peer_addr().unwrap().to_string();
        let local_addr = stream.local_addr().unwrap().to_string();
        Socket::from_stream(stream, peer_addr, local_addr)
    }

    fn in_flight_count(state: &NetState, socket_id: u64) -> usize
    {
        match state.sockets.get(&socket_id) {
            Some(Socket::Stream { in_flight, .. }) => *in_flight,
            _ => panic!("no stream with id {}", socket_id),
        }
    }

    #[test]
    fn ids_are_distinct_and_never_zero()
    {
        let (listen_id, stream_id) = test_sockets();
        assert!(listen_id > 0);
        assert!(stream_id > 0);
        assert_ne!(listen_id, stream_id);
    }

    // A listener id passed to a stream operation, or the reverse, has to read
    // as absent rather than matching the wrong socket
    #[test]
    fn lookups_tell_the_two_kinds_apart()
    {
        let (listen_id, stream_id) = test_sockets();

        assert!(get_listener(listen_id).is_some());
        assert!(get_stream(listen_id).is_none());
        assert!(listener_present(listen_id));

        assert!(get_stream(stream_id).is_some());
        assert!(get_listener(stream_id).is_none());
        assert!(!listener_present(stream_id));
    }

    #[test]
    fn unknown_ids_are_absent()
    {
        assert!(get_listener(u64::MAX).is_none());
        assert!(get_stream(u64::MAX).is_none());
        assert!(!listener_present(u64::MAX));
    }

    // This is what cancels an accept: the poll loop stops once net_close has
    // taken the listener out of the table
    #[test]
    fn removing_a_listener_clears_listener_present()
    {
        let (listen_id, _) = test_sockets();
        assert!(listener_present(listen_id));

        net_state().lock().unwrap().sockets.remove(&listen_id);
        assert!(!listener_present(listen_id));
    }

    // Closing a stream shuts the connection down, which is what wakes an
    // actor blocked in net_read
    #[test]
    fn closing_a_stream_shuts_it_down()
    {
        let (_, stream_id) = test_sockets();

        let stream = get_stream(stream_id).unwrap();
        net_state().lock().unwrap().sockets.remove(&stream_id);
        assert!(stream.shutdown(Shutdown::Both).is_ok());

        // A shut down stream reads as EOF rather than blocking
        let mut buf = [0u8; 8];
        assert_eq!((&*stream).read(&mut buf).unwrap(), 0);
    }

    // The guard from begin_blocking counts the call as in flight until it
    // is dropped, even on an early return
    #[test]
    fn in_flight_guard_counts_blocking_calls()
    {
        let (listen_id, stream_id) = test_sockets();
        assert!(begin_blocking(listen_id).is_none());

        let first = begin_blocking(stream_id).unwrap();
        let second = begin_blocking(stream_id).unwrap();
        assert_eq!(in_flight_count(&net_state().lock().unwrap(), stream_id), 2);

        drop(first);
        drop(second);
        assert_eq!(in_flight_count(&net_state().lock().unwrap(), stream_id), 0);

        // A guard outliving its stream, as after net_close, is harmless
        let guard = begin_blocking(stream_id).unwrap();
        net_state().lock().unwrap().sockets.remove(&stream_id);
        drop(guard);
    }

    // Reaping works on a table of its own, since sweeping the global one
    // would take sockets out from under the other tests
    #[test]
    fn reaping_removes_only_idle_streams()
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let mut state = NetState::default();
        state.sockets.insert(1, Socket::Listener {
            listener: Arc::new(listener),
            local_addr: addr.to_string(),
        });
        state.sockets.insert(2, test_stream(TcpStream::connect(addr).unwrap()));
        state.sockets.insert(3, test_stream(TcpStream::connect(addr).unwrap()));

        // Stream 3 has a call blocked on it
        if let Some(Socket::Stream { in_flight, .. }) = state.sockets.get_mut(&3) {
            *in_flight = 1;
        }

        // Nothing has been idle long enough yet
        let now = Instant::now();
        assert!(state.reap_stale(now).is_empty());
        assert_eq!(state.sockets.len(), 3);

        // Past the idle limit, only the stream nobody is blocked on goes
        let later = now + REAP_AFTER + Duration::from_secs(1);
        let reaped = state.reap_stale(later);
        assert_eq!(reaped.len(), 1);
        assert!(!state.sockets.contains_key(&2));
        assert!(state.sockets.contains_key(&1));
        assert!(state.sockets.contains_key(&3));
        assert_eq!(state.last_reap, later);
    }
}
