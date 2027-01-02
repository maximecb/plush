use std::cell::Cell;
use std::thread;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use crate::vm::{VM, Actor};
use crate::value::*;
use crate::ast::Expr;
use crate::str::Str;
use crate::*;

thread_local! {
    /// Message for the failure a `HostResult` is currently carrying.
    ///
    /// An actor owns its thread, and a host function never re-enters the
    /// interpreter, so at most one failure is ever in flight here: it is
    /// written as the call returns and taken by the caller that receives
    /// the `Value::ERR` standing for it
    static PENDING_ERROR: Cell<Option<Box<String>>> = const { Cell::new(None) };
}

/// What a host function, and every other call that can fail the same way,
/// returns: the value it produced, or `Value::ERR` if it failed.
///
/// A `Result` would be two words wide, and which of them holds the tag is
/// Rust's choice rather than something we can rely on, so a JIT emitting
/// the call could not know where to look. One word in the return register
/// is a shape `repr(transparent)` pins down, and it leaves the success
/// path with nothing to do but hand back the value it already has.
///
/// The message stays out of the returned word, which is what keeps the
/// check down to a compare against one constant. It also keeps the error
/// path from ever handing the collector a word that looks like a pointer
/// but is not a value.
#[must_use]
#[derive(Copy, Clone)]
#[repr(transparent)]
pub struct HostResult(Value);

/// The single word is the point of the type, not an incidental property:
/// it is what lets a host call return in one register and what a JIT
/// emitting that call will rely on. Adding a field to the struct, or
/// dropping `repr(transparent)`, breaks the build here rather than
/// quietly turning every host call back into a two-register return
const _: () = assert!(size_of::<HostResult>() == 8);
const _: () = assert!(size_of::<HostResult>() == size_of::<Value>());

/// Succeeding is the common case, and a host function almost always ends
/// on the value it just produced, so `val.into()` is how success is
/// normally spelled. `HostResult::ok` is the same thing named, for the
/// few places where the conversion would not be obvious from context
impl From<Value> for HostResult
{
    #[inline(always)]
    fn from(val: Value) -> HostResult
    {
        HostResult::ok(val)
    }
}

impl HostResult
{
    #[inline(always)]
    pub fn ok(val: Value) -> HostResult
    {
        debug_assert!(!val.is_err());
        HostResult(val)
    }

    /// Fail with a message. Out of line and cold: formatting the message
    /// is the caller's business, but boxing it and parking it here is
    /// code every failing host function would otherwise carry inline,
    /// which is what stops the simple ones from being leaf functions
    #[cold]
    #[inline(never)]
    pub fn err(msg: String) -> HostResult
    {
        PENDING_ERROR.with(|e| e.set(Some(Box::new(msg))));
        HostResult(Value::ERR)
    }

    /// Fail with a message formatted out of line. Taking the arguments by
    /// copy in a cold function keeps them out of memory on the hot path,
    /// where `format!` would otherwise force them onto the stack
    #[cold]
    #[inline(never)]
    pub fn err_with<F: FnOnce() -> String>(f: F) -> HostResult
    {
        Self::err(f())
    }

    #[inline(always)]
    pub fn is_err(self) -> bool
    {
        self.0.is_err()
    }

    /// The value produced, which is only meaningful on the success path
    #[inline(always)]
    pub fn value(self) -> Value
    {
        debug_assert!(!self.is_err());
        self.0
    }

    /// The value produced by a call that cannot fail, panicking with the
    /// message if it did after all
    #[inline(always)]
    pub fn unwrap(self) -> Value
    {
        if self.is_err() {
            panic!("{}", self.take_msg());
        }

        self.0
    }

    /// Take the message for the failure this result carries. Leaves the
    /// slot empty, so a message is reported once and only once
    #[cold]
    pub fn take_msg(self) -> String
    {
        debug_assert!(self.is_err());

        match PENDING_ERROR.with(|e| e.take()) {
            Some(msg) => *msg,
            None => "host call failed without reporting a message".to_string(),
        }
    }
}

/// Host function signature
/// Note: the in/out arg count should be fixed so
///       that we can JIT host calls efficiently
#[derive(Copy, Clone, Debug)]
pub enum FnPtr
{
    Fn0(fn(actor: &mut Actor) -> HostResult),
    Fn1(fn(actor: &mut Actor, a0: Value) -> HostResult),
    Fn2(fn(actor: &mut Actor, a0: Value, a1: Value) -> HostResult),
    Fn3(fn(actor: &mut Actor, a0: Value, a1: Value, a2: Value) -> HostResult),
    Fn4(fn(actor: &mut Actor, a0: Value, a1: Value, a2: Value, a3: Value) -> HostResult),
    Fn5(fn(actor: &mut Actor, a0: Value, a1: Value, a2: Value, a3: Value, a4: Value) -> HostResult),
    // Arities are only listed once a host function needs them, which is
    // why this jumps from five to seven
    Fn7(fn(actor: &mut Actor, a0: Value, a1: Value, a2: Value, a3: Value, a4: Value, a5: Value, a6: Value) -> HostResult),
    Fn8(fn(actor: &mut Actor, a0: Value, a1: Value, a2: Value, a3: Value, a4: Value, a5: Value, a6: Value, a7: Value) -> HostResult),
}

// This struct is needed in part because Rust doesn't allow direct
// function pointer equality comparison. It also allows us to store
// the name of the function for easier debugging
#[derive(Debug)]
pub struct HostFn
{
    pub name: &'static str,
    pub f: FnPtr,
}

impl HostFn
{
    pub fn num_params(&self) -> usize
    {
        use FnPtr::*;
        match self.f {
            Fn0(_) => 0,
            Fn1(_) => 1,
            Fn2(_) => 2,
            Fn3(_) => 3,
            Fn4(_) => 4,
            Fn5(_) => 5,
            Fn7(_) => 7,
            Fn8(_) => 8,
        }
    }
}

/// Pick the `FnPtr` variant for an arity. The table states the arity as
/// a number, and the compiler checks it against the signature of the
/// function it is paired with
macro_rules! host_fn_ptr {
    (0, $f:path) => { FnPtr::Fn0($f) };
    (1, $f:path) => { FnPtr::Fn1($f) };
    (2, $f:path) => { FnPtr::Fn2($f) };
    (3, $f:path) => { FnPtr::Fn3($f) };
    (4, $f:path) => { FnPtr::Fn4($f) };
    (5, $f:path) => { FnPtr::Fn5($f) };
    (7, $f:path) => { FnPtr::Fn7($f) };
    (8, $f:path) => { FnPtr::Fn8($f) };
}

/// Declare the table of host functions, in two groups. An entry names
/// the Rust function that implements it, along with its arity.
///
/// Plush code knows a global by that same name. A method's name carries
/// a type prefix, and several of them answer to the same bare name, so
/// each method gives the name it is called by.
///
/// Generating the id enum, the table and the name lookup from one list
/// is what keeps them in step: an id is always a valid index, and only
/// the globals are reachable by name.
macro_rules! def_host_fns {
    (
        globals { $($g_id:ident($g_argc:tt),)* }
        methods { $($m_name:ident: $m_id:ident($m_argc:tt),)* }
    ) => {
        pub const NUM_HOST_FNS: usize =
            0 $(+ { let _ = stringify!($g_id); 1 })*
              $(+ { let _ = stringify!($m_name); 1 })*;

        // Ids are stored in u16 instruction operands
        const _: () = assert!(NUM_HOST_FNS <= u16::MAX as usize);

        /// Identifies a host function by its position in `HOST_FNS`.
        /// Narrow enough to sit in an instruction operand.
        #[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
        #[allow(non_camel_case_types)]
        #[repr(u16)]
        pub enum HostFnId
        {
            // The first entry stands in for "not resolved yet", which is
            // what a call cache holds until its site has run
            #[default]
            $($g_id,)*
            $($m_id,)*
        }

        /// Every host function the VM provides, in `HostFnId` order.
        /// The table is immutable and shared by every actor, so looking
        /// one up costs an indexed load and no locking.
        pub static HOST_FNS: [HostFn; NUM_HOST_FNS] = [
            $(HostFn { name: stringify!($g_id), f: host_fn_ptr!($g_argc, $g_id) },)*
            $(HostFn { name: stringify!($m_name), f: host_fn_ptr!($m_argc, $m_id) },)*
        ];

        impl HostFnId
        {
            /// Look up a host function that Plush code can name directly.
            /// Methods are deliberately not reachable this way: they are
            /// found by the type they are defined on instead
            pub fn from_name(name: &str) -> Option<HostFnId>
            {
                match name {
                    $(stringify!($g_id) => Some(HostFnId::$g_id),)*
                    _ => None
                }
            }
        }
    };
}

impl HostFnId
{
    /// Recover an id from its index, as an instruction operand holds it.
    /// Codegen only encodes indices taken from a HostFnId, so the range
    /// is checked in debug builds only
    #[inline(always)]
    pub fn from_index(idx: u16) -> HostFnId
    {
        debug_assert!((idx as usize) < NUM_HOST_FNS);
        unsafe { std::mem::transmute(idx) }
    }

    /// Get the host function this id refers to
    pub fn get(self) -> &'static HostFn
    {
        &HOST_FNS[self as usize]
    }
}

use crate::array::*;
use crate::audio::*;
use crate::bytearray::*;
use crate::net::*;
use crate::libcore::*;
use crate::window::*;

def_host_fns! {
    // Functions Plush code names directly
    globals {
        time_epoch(0),
        time_monotonic(0),
        cmd_num_args(0),
        cmd_get_arg(1),
        cmd_get_arg_or(2),
        print(1),
        println(1),
        readln(0),
        fs_read_file(1),
        fs_read_file_utf8(1),
        fs_write_file(2),
        fs_make_dir(1),
        fs_list_dir(1),
        gc_shrink_heap(1),
        gc_collect(0),
        gc_mem_size(0),
        actor_id(0),
        actor_parent(0),
        actor_sleep(1),
        actor_spawn(1),
        actor_join(1),
        actor_send(2),
        actor_recv(0),
        actor_poll(0),
        window_create(4),
        window_draw_frame(2),
        window_lock_mouse(2),
        audio_open_output(2),
        audio_write_samples(2),
        audio_open_input(2),
        audio_read_samples(4),
        net_listen(1),
        net_connect(1),
        net_accept(1),
        net_peer_addr(1),
        net_local_addr(1),
        net_read(4),
        net_write(4),
        net_shutdown_write(1),
        net_close(1),
        net_set_timeout(2),
        exit(1),
    }

    // Methods on primitive types, found through `libcore::get_method`
    methods {
        to_s: true_to_s(1),
        to_s: false_to_s(1),
        to_s: nil_to_s(1),

        abs: int64_abs(1),
        sign: int64_sign(1),
        min: int64_min(2),
        max: int64_max(2),
        clip: int64_clip(3),
        idiv: int64_idiv(2),
        to_f: int64_to_f(1),
        to_s: int64_to_s(1),
        comma_sep: int64_comma_sep(1),
        to_hex: int64_to_hex(2),

        abs: float64_abs(1),
        sign: float64_sign(1),
        ceil: float64_ceil(1),
        floor: float64_floor(1),
        trunc: float64_trunc(1),
        sin: float64_sin(1),
        cos: float64_cos(1),
        tan: float64_tan(1),
        atan: float64_atan(1),
        sqrt: float64_sqrt(1),
        min: float64_min(2),
        max: float64_max(2),
        clip: float64_clip(3),
        pow: float64_pow(2),
        exp: float64_exp(1),
        ln: float64_ln(1),
        to_f: float64_to_f(1),
        to_s: float64_to_s(1),
        format_decimals: float64_format_decimals(2),

        from_codepoint: string_from_codepoint(2),
        from_utf8: string_from_utf8(4),
        join: string_join(2),
        byte_at: string_byte_at(2),
        char_at: string_char_at(2),
        slice: string_slice(3),
        parse_int: string_parse_int(2),
        parse_float: string_parse_float(1),
        find: string_find(2),
        trim: string_trim(1),
        upper: string_upper(1),
        lower: string_lower(1),
        lpad: string_lpad(3),
        rpad: string_rpad(3),
        split: string_split(2),
        to_s: string_to_s(1),

        with_size: array_with_size(3),
        push: array_push(2),
        pop: array_pop(1),
        remove: array_remove(2),
        insert: array_insert(3),
        append: array_append(2),
        resize: array_resize(3),
        slice: array_slice(3),

        with_size: ba_with_size(2),
        load_u32: ba_load_u32(2),
        store_u32: ba_store_u32(3),
        load_u16: ba_load_u16(2),
        store_u16: ba_store_u16(3),
        load_f32: ba_load_f32(2),
        store_f32: ba_store_f32(3),
        get_u32: ba_get_u32(2),
        set_u32: ba_set_u32(3),
        get_f32: ba_get_f32(2),
        set_f32: ba_set_f32(3),
        push_u8: ba_push_u8(2),
        push_u16: ba_push_u16(2),
        push_u32: ba_push_u32(2),
        push_string: ba_push_string(2),
        dot_f32: ba_dot_f32(7),
        axpy_f32: ba_axpy_f32(8),
        to_hex: ba_to_hex(1),
        num_u32: ba_num_u32(1),
        memcpy: ba_memcpy(5),
        resize: ba_resize(2),
        clear: ba_clear(1),
        zero_fill: ba_zero_fill(1),
        fill_u32: ba_fill_u32(4),

        has: dict_has(2),
        get_or: dict_get_or(3),
        keys: dict_keys(1),
        num_keys: dict_num_keys(1),
        remove: dict_remove(2),

        dump_bytecode: fun_dump_bytecode(1),
    }
}

/// Get a non-function host constant by name.
/// Returns an AST expression node for the constant,
/// because we want host constants to be resolved early
pub fn get_host_const(name: &str, in_main_unit: bool) -> Option<Expr>
{
    // This constant is only true inside the main unit
    if name == "MAIN_UNIT" {
        return Some(if in_main_unit { Expr::True } else { Expr::False });
    }

    None
}

/// Reference point for the monotonic clock, shared by all actors
static MONOTONIC_START: OnceLock<Instant> = OnceLock::new();

/// Start the monotonic clock, so that it reads near zero at VM startup
pub fn init_monotonic()
{
    MONOTONIC_START.get_or_init(Instant::now);
}

/// Get the wall-clock time in seconds since the Unix epoch
pub fn time_epoch(actor: &mut Actor) -> HostResult
{
    // A clock set before 1970 yields a negative time rather than a panic
    let secs = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    };

    actor.float64(secs).into()
}

/// Get the time in seconds on a clock that never goes backward
pub fn time_monotonic(actor: &mut Actor) -> HostResult
{
    let secs = MONOTONIC_START.get_or_init(Instant::now).elapsed().as_secs_f64();
    actor.float64(secs).into()
}

/// Get the number of command-line arguments
pub fn cmd_num_args(_actor: &mut Actor) -> HostResult
{
    let num_args = crate::REST_ARGS.lock().unwrap().len();
    Value::fixnum(num_args as i64).into()
}

/// Get a command-line argument string by index
pub fn cmd_get_arg_or(actor: &mut Actor, idx: Value, default: Value) -> HostResult
{
    let idx = unwrap_usize!(idx);

    let args = crate::REST_ARGS.lock().unwrap();

    if idx >= args.len() {
        return default.into();
    }

    let arg_str = &args[idx];

    actor.gc_check(
        Str::alloc_size(arg_str.len()),
        &mut [],
    );

    Str::new(arg_str, &mut actor.alloc).into()
}

/// Get a command-line argument string by index
pub fn cmd_get_arg(actor: &mut Actor, idx: Value) -> HostResult
{
    cmd_get_arg_or(actor, idx, Value::NIL)
}

/// Print a value to stdout
pub fn print(_actor: &mut Actor, v: Value) -> HostResult
{
    match v.type_of() {
        Type::String => print!("{}", v.as_str()),
        Type::Int64 => print!("{}", v.to_i64().unwrap()),
        Type::Float64 => print!("{}", v.to_f64().unwrap()),
        Type::Bool => print!("{}", v.as_bool()),
        Type::Nil => print!("nil"),
        _ => print!("{:?}", v)
    }

    // Rust line-buffers stdout, so without this a program that prints
    // incrementally without newlines shows nothing until its buffer fills
    use std::io::Write;
    let _ = std::io::stdout().flush();

    Value::NIL.into()
}

/// Print a value to stdout, followed by a newline
fn println(actor: &mut Actor, v: Value) -> HostResult
{
    let res = print(actor, v);

    if res.is_err() {
        return res;
    }

    println!();
    Value::NIL.into()
}

/// Read one line of input from stdin, returning nil on EOF
fn readln(actor: &mut Actor) -> HostResult
{
    let mut line = String::new();

    match std::io::stdin().read_line(&mut line) {
        Ok(0) => Value::NIL.into(),

        Ok(_) => {
            actor.gc_check(
                Str::alloc_size(line.len()),
                &mut [],
            );

            Str::new(&line, &mut actor.alloc).into()
        }

        Err(e) => error!("failed to read line from stdin: {}", e),
    }
}

/// Do some basic safety checking (sandboxing) to minimize
/// security risks for file accesses
fn is_safe_path(file_path: &str) -> bool
{
    use std::path::{PathBuf, Component};
    use std::fs::canonicalize;

    let file_path = file_path.trim();
    let mut file_path = PathBuf::from(file_path);

    // Guard against parent-directory traversal and against touching the
    // source code and tooling directories of the project itself. Checking
    // the requested path before canonicalization ensures that paths with
    // non-existent prefixes (e.g. "x/../../escaped") cannot bypass the check
    // when trailing components are popped below.
    for comp in file_path.components() {
        match comp {
            Component::ParentDir => return false,

            Component::Normal(name) => {
                match name.to_string_lossy().to_lowercase().as_str() {
                    "src" | ".cargo" | "cargo.toml" | "cargo.lock" |
                    ".git" | ".github" => return false,
                    _ => {}
                }
            }

            _ => {}
        }
    }

    // Reject extensions associated with executable, script or
    // loadable library files. The comparison is case-insensitive
    // because some filesystems (e.g. macOS, Windows) treat "EXE"
    // and "exe" as referring to the same file, so a case-sensitive
    // check would be trivially bypassable.
    if let Some(ext) = file_path.extension() {
        match ext.to_string_lossy().to_lowercase().as_str() {
            // Windows executables and scripts
            "exe" | "com" | "scr" | "msi" | "cpl" | "dll" |
            "bat" | "cmd" | "ps1" | "psm1" | "vbs" | "vbe" |
            "js" | "jse" | "wsf" | "wsh" | "hta" | "jar" |
            // Unix/macOS executables, libraries and shell scripts
            "sh" | "bash" | "zsh" | "csh" | "ksh" | "fish" |
            "command" | "so" | "dylib" | "app" | "out" |
            // Interpreted language sources
            "py" | "pyc" | "pyo" | "rb" | "pl" | "php" | "lua"
                => return false,
            _ => {}
        }
    }

    // If this is a file that does not exist yet, pop the trailing
    // components from the path. This is necessary for the canonicalize
    // function to work
    while !file_path.exists() {
        file_path.pop();

        if file_path.as_os_str().is_empty() {
            file_path = PathBuf::from(".");
        }
    }

    // Get the absolute path for the file, resolving symlinks
    let file_path = canonicalize(&file_path).unwrap();
    //println!("Canonical path: {:?}", file_path);

    // Don't allow access to the current executable
    let current_exe = std::env::current_exe().unwrap();
    let current_exe = canonicalize(&current_exe).unwrap();
    if file_path == current_exe {
        println!("file path is current exe");
        return false;
    }

    // On Unix/Linux platforms, deny access to files marked as executable
    #[cfg(unix)]
    if file_path.exists() && !file_path.is_dir() {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&file_path).unwrap();
        let permissions = metadata.permissions();
        let mode = permissions.mode();
        if (mode & 0o111) != 0 {
            println!("mode is executable");
            return false;
        }
    }

    // Get the current working directory
    let cwd = std::env::current_dir().unwrap();
    let cwd = canonicalize(&cwd).unwrap();
    //println!("Canonical cwd: {:?}", cwd);

    let home = std::env::home_dir()
        .and_then(|home| canonicalize(home).ok());

    // Treat the home directory itself as an unsafe sandbox root
    if let Some(home) = home.as_ref() {
        if cwd == *home && file_path.starts_with(home) {
            return false;
        }
    }

    // If the file path is inside the current working directory, allow access
    if file_path.starts_with(cwd) {
        return true;
    }

    // Parse the rest arguments
    let rest_args = crate::parse_args(std::env::args().collect()).rest;

    // For each rest argument supplied on the command-line
    for arg in rest_args {
        let arg_path = PathBuf::from(arg);

        // If this is not a valid path, ignore it
        if !arg_path.exists() {
            continue;
        }

        let arg_path = canonicalize(&arg_path).unwrap();

        // Don't grant blanket access to the home directory
        if let Some(home) = home.as_ref() {
            if arg_path == *home {
                return false;
            }
        }

        // We can allow access to files in directories
        // explicitly specified on the command-line
        if arg_path.is_dir() {
            if file_path.starts_with(&arg_path) {
                return true;
            }
        }

        // We can allow access to files explicitly
        // specified on the command-line
        if arg_path.is_file() && file_path == arg_path {
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests
{
    use crate::host::is_safe_path;

    #[test]
    fn home_directory_is_not_an_allowed_cwd()
    {
        const CHILD_ENV: &str = "PLUSH_TEST_HOME_CWD";

        let Some(home) = std::env::home_dir() else {
            return;
        };

        if std::env::var_os(CHILD_ENV).is_some() {
            let cwd = std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
            let home = std::fs::canonicalize(home).unwrap();
            assert_eq!(cwd, home);
            assert!(!is_safe_path(".ssh/id_ed25519"));
            return;
        }

        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("host::tests::home_directory_is_not_an_allowed_cwd")
            .env(CHILD_ENV, "1")
            .current_dir(home)
            .status()
            .unwrap();

        assert!(status.success());
    }

    #[test]
    fn safe_path()
    {
        assert!(!is_safe_path("/"));
        assert!(!is_safe_path("/root"));
        assert!(!is_safe_path("/usr/bin"));
        assert!(!is_safe_path("/home/user"));
        assert!(!is_safe_path(".."));
        assert!(!is_safe_path("x/../../escaped"));
        assert!(!is_safe_path("docs/../../escaped"));
        assert!(!is_safe_path("docs/../README.md"));
        assert!(!is_safe_path("a/b/.."));
        assert!(!is_safe_path("run_me.sh"));
        assert!(!is_safe_path("run_me.exe"));

        // Other executable/script/library extensions are unsafe
        assert!(!is_safe_path("lib.dylib"));
        assert!(!is_safe_path("script.py"));
        assert!(!is_safe_path("app.jar"));

        // The blocklist must not be bypassable by changing the case
        assert!(!is_safe_path("run_me.SH"));
        assert!(!is_safe_path("MALWARE.Exe"));

        // Reject access to the UVM project's own source and tooling dirs
        assert!(!is_safe_path("src/main.rs"));
        assert!(!is_safe_path("vm/src/host.rs"));
        assert!(!is_safe_path(".cargo/config.toml"));
        assert!(!is_safe_path(".git/config"));
        assert!(!is_safe_path(".github/workflows/test.yml"));
        assert!(!is_safe_path("../.git/config"));

        // The manifest files are guarded as whole-name components
        // (the extension is part of the component, not separate)
        assert!(!is_safe_path("Cargo.toml"));
        assert!(!is_safe_path("Cargo.lock"));
        assert!(!is_safe_path("vm/Cargo.toml"));

        // The project-dir blocklist is also case-insensitive
        assert!(!is_safe_path("SRC/main.rs"));
        assert!(!is_safe_path(".GitHub/workflows/test.yml"));
        assert!(!is_safe_path("CARGO.TOML"));

        // Home directory access is not safe
        if let Some(home_path) = std::env::home_dir() {
            let home_path = home_path.to_str().unwrap();
            assert!(!is_safe_path(home_path));
        }

        // Safe paths inside CWD
        assert!(is_safe_path("."));
        assert!(is_safe_path("foo.txt"));
        assert!(is_safe_path("foo..bar.txt"));
        assert!(is_safe_path("data.csv"));
        assert!(is_safe_path("docs/language.md"));
    }

    #[test]
    fn host_fn_ids()
    {
        use crate::host::HostFnId;

        // The id enum and the table are generated from one list, so an
        // id has to land on the entry it was declared with
        assert_eq!(HostFnId::print.get().name, "print");
        assert_eq!(HostFnId::ba_fill_u32.get().name, "fill_u32");
        assert_eq!(HostFnId::float64_clip.get().num_params(), 3);

        assert_eq!(HostFnId::from_name("println"), Some(HostFnId::println));
        assert_eq!(HostFnId::from_name("gc_collect"), Some(HostFnId::gc_collect));
        assert_eq!(HostFnId::from_name("gc_mem_size"), Some(HostFnId::gc_mem_size));
        assert_eq!(HostFnId::from_name("vm_gc_collect"), None);
        assert_eq!(HostFnId::from_name("nope"), None);

        // Methods are not reachable as globals, even though they sit in
        // the same table
        assert_eq!(HostFnId::from_name("to_s"), None);
        assert_eq!(HostFnId::from_name("int64_abs"), None);
    }
}

/// Read the contents of an entire file into a ByteArray object
fn fs_read_file(actor: &mut Actor, file_path: Value) -> HostResult
{
    use crate::bytearray::ByteArray;

    let file_path = unwrap_str!(file_path);

    if !is_safe_path(&file_path) {
        error!("requested file path breaks sandboxing rules: {}", file_path);
    }

    let bytes: Vec<u8> = match std::fs::read(file_path) {
        Err(e) => error!("failed to read file '{}': {}", file_path, e),
        Ok(bytes) => bytes
    };

    actor.gc_check(
        ByteArray::alloc_size(bytes.len()),
        &mut [],
    );

    let ba = ByteArray::with_size(bytes.len(), &mut actor.alloc);
    unsafe { ba.as_ba().get_slice_mut(0, bytes.len()).copy_from_slice(&bytes) };
    ba.into()
}

/// Read the contents of an entire file encoded as valid UTF-8
fn fs_read_file_utf8(actor: &mut Actor, file_path: Value) -> HostResult
{
    let file_path = unwrap_str!(file_path);

    if !is_safe_path(&file_path) {
        error!("requested file path breaks sandboxing rules: {}", file_path);
    }

    let s: String = match std::fs::read_to_string(file_path) {
        Err(e) => error!("failed to read UTF-8 file '{}': {}", file_path, e),
        Ok(s) => s
    };

    actor.gc_check(
        Str::alloc_size(s.len()),
        &mut [],
    );

    Str::new(&s, &mut actor.alloc).into()
}

/// Writes the contents of a ByteArray to a file
fn fs_write_file(_actor: &mut Actor, file_path: Value, bytes: Value) -> HostResult
{
    let file_path = unwrap_str!(file_path);
    let bytes = unwrap_ba!(bytes);
    let bytes = unsafe { bytes.get_slice(0, bytes.num_bytes()) };

    if !is_safe_path(&file_path) {
        error!("requested file path breaks sandboxing rules: {}", file_path);
    }

    match std::fs::write(file_path, &bytes) {
        Err(e) => error!("failed to write file '{}': {}", file_path, e),
        Ok(()) => Value::NIL.into()
    }
}

/// Create a directory, along with any missing parent directories.
/// Succeeds if the directory already exists.
fn fs_make_dir(_actor: &mut Actor, dir_path: Value) -> HostResult
{
    let dir_path = unwrap_str!(dir_path);

    if !is_safe_path(&dir_path) {
        error!("requested file path breaks sandboxing rules: {}", dir_path);
    }

    match std::fs::create_dir_all(dir_path) {
        Err(e) => error!("failed to create directory '{}': {}", dir_path, e),
        Ok(()) => Value::NIL.into()
    }
}

/// List the entries of a directory as a sorted array of names.
/// Directory names end with a slash.
fn fs_list_dir(actor: &mut Actor, dir_path: Value) -> HostResult
{
    let dir_path = unwrap_str!(dir_path);

    if !is_safe_path(&dir_path) {
        error!("requested file path breaks sandboxing rules: {}", dir_path);
    }

    let entries = match std::fs::read_dir(dir_path) {
        Err(e) => error!("failed to list directory '{}': {}", dir_path, e),
        Ok(entries) => entries
    };

    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { continue };

        // Skip names that are not valid UTF-8, as they couldn't be opened
        let Ok(mut name) = entry.file_name().into_string() else { continue };

        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            name.push('/');
        }

        names.push(name);
    }
    names.sort();

    // The extra 8 bytes per string cover rounding each one up to the
    // allocation alignment
    let total_len: usize = names.iter().map(|s| s.len()).sum();
    actor.gc_check(
        Array::alloc_size(names.len()) +
        names.len() * Str::alloc_size(8) +
        total_len,
        &mut []
    );

    let array = Array::with_capacity(names.len(), &mut actor.alloc);
    for name in &names {
        let s = Str::new(name, &mut actor.alloc);
        array.as_arr().push(s, &mut actor.alloc);
    }

    array.into()
}

/// Shrink the heap to a smaller size
fn gc_shrink_heap(actor: &mut Actor, new_size: Value) -> HostResult
{
    let new_size = unwrap_usize!(new_size);

    if new_size > actor.alloc.mem_size() {
        error!("requested heap size is larger than the current heap size");
    }

    if actor.alloc.bytes_used() > new_size {
        error!("requested heap size is smaller than bytes currently allocated");
    }

    actor.alloc.shrink_to(new_size);

    Value::NIL.into()
}

/// Manually trigger garbage collection in the current actor
fn gc_collect(actor: &mut Actor) -> HostResult
{
    actor.gc_collect(0, &mut []);
    Value::NIL.into()
}

/// Total committed capacity of the current actor's GC and message heaps
fn gc_mem_size(actor: &mut Actor) -> HostResult
{
    // Other actors may be copying messages into this actor's incoming heap.
    // Hold its lock only long enough to read the capacity, and release it
    // before constructing the return value through `actor` below.
    let msg_mem_size = {
        let msg_alloc = actor.msg_alloc.lock().unwrap();
        msg_alloc.mem_size()
    };

    let mem_size = actor.alloc.mem_size() + msg_mem_size;
    actor.int64(mem_size as i64).into()
}

/// Get the handle of the current actor
fn actor_id(actor: &mut Actor) -> HostResult
{
    Value::handle(HandleKind::Actor, actor.actor_id).into()
}

/// Get the handle of the parent actor, or nil for the main actor
fn actor_parent(actor: &mut Actor) -> HostResult
{
    let parent = match actor.parent_id {
        Some(actor_id) => Value::handle(HandleKind::Actor, actor_id),
        None => Value::NIL,
    };

    parent.into()
}

/// Make the current actor sleep for a number of seconds
fn actor_sleep(_actor: &mut Actor, secs: Value) -> HostResult
{
    if !secs.is_num() {
        error!("actor_sleep expects a number of seconds");
    }

    let secs = secs.num_as_f64();
    let duration = match Duration::try_from_secs_f64(secs) {
        Ok(d) => d,
        Err(_) => error!("invalid sleep duration: {} seconds", secs),
    };

    thread::sleep(duration);
    Value::NIL.into()
}

/// Spawn a new actor
/// Takes a function to call as argument
/// Returns an actor id
fn actor_spawn(actor: &mut Actor, fun: Value) -> HostResult
{
    if fun.to_clos().is_none() && !fun.is_fun() {
        error!("actor_spawn received non-function value");
    }

    // The new actor is started with no arguments. Checking here reports the
    // problem at the spawn site instead of inside the actor being spawned.
    let fun_id = fun.to_fun_id().unwrap();
    let num_params = actor.get_num_params(fun_id);
    if num_params != 0 {
        error!(
            "function passed to actor_spawn should take no arguments, but takes {}",
            num_params
        );
    }

    let actor_id = VM::new_actor(actor, fun, vec![]);
    Value::handle(HandleKind::Actor, actor_id).into()
}

/// Wait for a thread to terminate, produce the return value
fn actor_join(actor: &mut Actor, actor_id: Value) -> HostResult
{
    let id = unwrap_handle!(actor_id, HandleKind::Actor);
    VM::join_actor(&actor.vm, actor.actor_id, id)
}

/// Send a message to an actor
/// This will return false in case of failure
fn actor_send(actor: &mut Actor, actor_id: Value, msg: Value) -> HostResult
{
    let actor_id = unwrap_handle!(actor_id, HandleKind::Actor);
    let res = actor.send(actor_id, msg);

    Value::bool_val(res.is_ok()).into()
}

/// Receive a message from the current actor's queue
/// This will block until a message is available
fn actor_recv(actor: &mut Actor) -> HostResult
{
    actor.recv().into()
}

/// Receive a message from the current actor's queue
/// This will block until a message is available
fn actor_poll(actor: &mut Actor) -> HostResult
{
    let msg = match actor.try_recv() {
        Some(msg_val) => msg_val,
        None => Value::NIL,
    };

    msg.into()
}

/// End program execution
fn exit(_actor: &mut Actor, val: Value) -> HostResult
{
    let val = (unwrap_i64!(val) & 0xFF) as i32;
    std::process::exit(val);
}
