use rustc_hash::FxHashMap as HashMap;
use std::thread;
use std::sync::{Arc, Weak, Mutex, mpsc};
use std::time::Duration;
use crate::dict::Dict;
#[cfg(feature = "log_gc")]
use crate::utils::thousands_sep;
use crate::ast::{Program, FunId, ClassId, Class, ERROR_ID};
use crate::alloc::{Alloc, Header, Tag, HEADER_SIZE, INIT_SIZE, MSG_INIT_SIZE};
use crate::object::Object;
use crate::closure::Closure;
use crate::array::Array;
use crate::bytearray::ByteArray;
use crate::codegen::{CatchHandler, CompiledFun};
use crate::lexer::SrcPos;
use crate::insns::{self, NameId, Opcode};
use crate::gc::{undo_forwarding, Copier, StrTable, UndoLog};
use crate::host::*;
use crate::str::Str;
use crate::value::*;
use crate::insns::Insn;

use std::mem::size_of;
use std::ops::{Add, Sub, Mul};

/// How many bytes of undrained messages a sender will let pile up in a
/// receiver's message allocator before waiting for it to catch up.
const MSG_BACKLOG_LIMIT: usize = 64 * 1024 * 1024;

// Value stack size limit
const STACK_LIMIT: usize = 256 * 1024;

/// How many frames of a backtrace to print from the top and the bottom of
/// the stack. A stack overflow has too many frames to print them all
const BACKTRACE_TOP: usize = 20;
const BACKTRACE_BOTTOM: usize = 5;

/// Cache for a field access site. The name is what the site was compiled
/// for; the key and slot are what it last resolved to.
///
/// The key is the low half of an object's block header, which holds the
/// tag and the class id together. Comparing it checks both that the
/// value points at an object and that the object has the right class,
/// in one compare against a word the fast path has already loaded.
struct PropCache
{
    name: NameId,
    key: u32,
    slot_idx: u32,
}

/// Cache for a call site whose callee is not statically known.
///
/// A dynamic call guards on the function value it last resolved to, a
/// method call on the class it last looked the name up on, and a host
/// method on the type tag in the instruction. A site that has resolved
/// records everything the frame needs, so the call itself is a push and
/// a jump
#[derive(Default)]
struct CallCache
{
    name: NameId,

    // Low half of the header of the object the site last looked the
    // method up on, which is what a method call guards against
    key: u32,

    // Callee the site resolved to
    fun_id: FunId,
    entry_pc: u32,
    frame_size: u16,

    // Set for a constructor site, which allocates before it calls
    num_slots: u16,

    // Set for a host method site, which the type tag guards
    host_fn: HostFnId,
}


// This error macro is used inside host functions and inside the VM's own
// slow paths, which report failure the same way: they return `Value::ERR`
// and leave the message where the caller can pick it up.
//
// The interpreter loop defines an `error!` of its own, which shadows this
// one there. That one has nowhere to return to, so it reports the error
// and ends the program instead.
//
// A host function's own name is redundant here: `call_host_unchecked`
// already prefixes it onto the message for every call it dispatches, so
// call sites only need the two-argument form when they have some other
// context worth keeping (e.g. the instruction name `unwrap_val!` passes
// along for VM-internal errors)
#[macro_export]
macro_rules! error {
    ($requester: literal, $format_str:literal $(, $arg:expr)* $(,)?) => {{
        return $crate::host::HostResult::err_with(
            move || format!($format_str $(, $arg)*)
        );
    }};

    ($format_str:literal $(, $arg:expr)* $(,)?) => {{
        return $crate::host::HostResult::err_with(
            move || format!($format_str $(, $arg)*)
        );
    }};
}

/// Mesage to be sent to an actor
pub struct Message
{
    // Sender actor id
    // Can be none when the message is a callback
    #[allow(dead_code)]
    sender: u64,

    // Message to be sent
    msg: Value,

    // Number of bytes the message occupies in the receiver's message
    // allocator. The receiver uses this to make room in its own heap
    // before copying the message out.
    size: usize,
}

#[derive(Copy, Clone, Debug)]
struct StackFrame
{
    // Function currently executing
    fun: Value,

    // Previous base pointer at the time of call
    prev_bp: usize,

    // How far the stack reached in the caller's frame, which is what a
    // return restores. The callee's frame starts inside the caller's, so
    // this is what tells the two apart
    prev_top: usize,

    // Return address
    ret_addr: usize,
}

pub struct Actor
{
    // Actor id
    pub actor_id: u64,

    // Parent actor id
    pub parent_id: Option<u64>,

    // Parent VM
    pub vm: Arc<Mutex<VM>>,

    // Private allocator
    pub alloc: Alloc,

    // Allocator for incoming messages
    pub msg_alloc: Arc<Mutex<Alloc>>,

    // Message queue receiver endpoint
    queue_rx: mpsc::Receiver<Message>,

    // Spare allocator used as to-space for copying GC
    to_space: Option<Alloc>,

    // Strings copied during the current copy, so that equal strings can
    // share one allocation. Forwarding pointers work by address, so
    // nothing else would deduplicate them.
    str_table: StrTable,

    // Headers overwritten with forwarding addresses, kept when copying
    // out of this actor's own heap so that they can be put back
    undo_log: UndoLog,

    // Cache of actor ids to message queue endpoints
    actor_map: HashMap<u64, ActorTx>,

    // Global variable slots
    globals: Vec<Value>,

    // Value stack
    stack: Vec<Value>,

    // List of stack frames (activation records)
    frames: Vec<StackFrame>,

    // Map of classes referenced by this actor
    classes: HashMap<ClassId, Class>,

    // Map of compiled functions
    funs: HashMap<FunId, CompiledFun>,

    // Array of compiled instructions
    pub(crate) insns: Vec<Insn>,

    // Exception catch handlers for all compiled functions, indexed by
    // `CompiledFun::{catch_start, catch_len}`
    pub(crate) catch_handlers: Vec<CatchHandler>,

    // Source position of each compiled instruction, parallel to `insns`.
    // Bytecode is compiled per actor, and can be specialized on values
    // only that actor knows, so the mapping belongs to the actor too
    insn_pos: Vec<SrcPos>,

    // Heap constants the compiled code refers to. Instructions hold an
    // index into this rather than a heap pointer, so the collector traces
    // the pool and never walks the instruction stream
    consts: Vec<Value>,

    // Slots of the constants that can be shared, keyed by their bits.
    // Heap values are left out on purpose: their bits are an address the
    // collector can change, and a later allocation landing on a freed one
    // would match a slot holding something else
    const_idxs: HashMap<u64, u32>,

    // Interned field and method names. Instructions name a field or a
    // method by id; `name_strs` holds the matching heap string, which the
    // dictionary paths need as a key
    names: Vec<String>,
    name_ids: HashMap<String, NameId>,
    name_strs: Vec<Value>,

    // Inline caches, one entry per site that can resolve to more than one
    // thing. Holding the payload out of line is what keeps an instruction
    // within a single word
    prop_caches: Vec<PropCache>,
    call_caches: Vec<CallCache>,
}

/// Why an integer operation produced no result
fn int_op_error(insn: &str, divisor: i64) -> String
{
    if divisor == 0 {
        format!("division by zero in {}", insn)
    } else {
        format!("integer overflow in {}", insn)
    }
}

/// Check that a shift amount is below the word size. Bits shifted past
/// either end are dropped, but an amount out of range is an error
fn shift_amount(insn: &str, amount: i64) -> Result<u32, String>
{
    match u32::try_from(amount) {
        Ok(n) if n < 64 => Ok(n),
        _ => Err(format!("shift amount {} out of range in {}", amount, insn)),
    }
}

/// Slow path of an arithmetic instruction: integers that don't fit a
/// fixnum, floats, and mixed operands. `$checked` is the i64 operation
/// and `$op` the float one.
macro_rules! num_slow_path {
    ($name: ident, $insn: literal, $checked: ident, $op: tt) => {
        #[cold]
        #[inline(never)]
        fn $name(&mut self, v0: Value, v1: Value) -> HostResult
        {
            if let (Some(a), Some(b)) = (v0.to_i64(), v1.to_i64()) {
                return match a.$checked(b) {
                    Some(r) => self.int64(r).into(),
                    None => HostResult::err(int_op_error($insn, b)),
                };
            }

            if v0.is_num() && v1.is_num() {
                let r = v0.num_as_f64() $op v1.num_as_f64();
                return self.float64(r).into();
            }

            // Spelled out rather than through `error!`: the instruction
            // name is a literal, and would bind as that macro's leading
            // requester argument
            HostResult::err(
                format!("unsupported operand types for {}: {:?} and {:?}", $insn, v0, v1)
            )
        }
    }
}

/// Slow path of an instruction that only accepts integers. `$op` is
/// the operation, and produces an error where it is undefined.
macro_rules! int_slow_path {
    ($name: ident, $insn: literal, $op: expr) => {
        #[cold]
        #[inline(never)]
        fn $name(&mut self, v0: Value, v1: Value) -> HostResult
        {
            let a = unwrap_i64!(v0, $insn);
            let b = unwrap_i64!(v1, $insn);

            let r: Result<i64, String> = ($op)(a, b);

            match r {
                Ok(r) => self.int64(r).into(),
                Err(msg) => HostResult::err(msg),
            }
        }
    }
}

/// Slow path of a comparison: boxed integers, floats and strings.
/// The outcome is a boolean, handed back as a `Value` so that failure
/// travels the same way it does everywhere else
macro_rules! cmp_slow_path {
    ($name: ident, $insn: literal, $op: tt, $rev_op: tt) => {
        #[cold]
        #[inline(never)]
        fn $name(v0: Value, v1: Value) -> HostResult
        {
            macro_rules! bool_val {
                ($b: expr) => { Value::bool_val($b).into() }
            }

            if let (Some(a), Some(b)) = (v0.to_i64(), v1.to_i64()) {
                return bool_val!(a $op b);
            }

            if v0.is_num() && v1.is_num() {
                return match (v0.to_i64(), v1.to_i64()) {
                    (Some(a), None) => bool_val!(int_float_cmp!(a, v1.to_f64().unwrap(), $op)),
                    (None, Some(b)) => bool_val!(int_float_cmp!(b, v0.to_f64().unwrap(), $rev_op)),
                    (None, None) => bool_val!(v0.to_f64().unwrap() $op v1.to_f64().unwrap()),
                    (Some(_), Some(_)) => unreachable!(),
                };
            }

            if v0.is_string() && v1.is_string() {
                return bool_val!(v0.as_str() $op v1.as_str());
            }

            // See the note in `num_slow_path!` on not using `error!` here
            HostResult::err(
                format!("unsupported types in {}: {:?} and {:?}", $insn, v0, v1)
            )
        }
    }
}

cmp_slow_path!(cmp_lt, "less-than", <, >);
cmp_slow_path!(cmp_le, "less-than-or-equal", <=, >=);
cmp_slow_path!(cmp_gt, "greater-than", >, <);
cmp_slow_path!(cmp_ge, "greater-than-or-equal", >=, <=);

impl Actor
{
    pub fn new(
        actor_id: u64,
        parent_id: Option<u64>,
        vm: Arc<Mutex<VM>>,
        alloc: Alloc,
        msg_alloc: Arc<Mutex<Alloc>>,
        queue_rx: mpsc::Receiver<Message>,
        globals: Vec<Value>,
    ) -> Self
    {
        Self {
            actor_id,
            parent_id,
            vm,
            alloc,
            msg_alloc,
            queue_rx,
            globals,
            to_space: None,
            str_table: StrTable::default(),
            undo_log: UndoLog::default(),
            actor_map: HashMap::default(),
            stack: Vec::default(),
            frames: Vec::default(),
            insns: Vec::default(),
            catch_handlers: Vec::default(),
            insn_pos: Vec::default(),
            classes: HashMap::default(),
            funs: HashMap::default(),
            consts: Vec::default(),
            const_idxs: HashMap::default(),
            names: Vec::default(),
            name_ids: HashMap::default(),
            name_strs: Vec::default(),
            prop_caches: Vec::default(),
            call_caches: Vec::default(),
        }
    }

    /// Copy a received message out of the message allocator and into this
    /// actor's own heap. Doing this on receipt means nothing the actor can
    /// reach ever lives outside its own heap, so the message allocator is
    /// a plain transfer buffer that the GC never has to look at.
    fn take_msg(&mut self, msg: Message) -> Value
    {
        if !msg.msg.is_heap() {
            return msg.msg;
        }

        // Make room for the copy first. The message is not reachable from
        // any root yet, so a collection here does not need to know about
        // it: it stays put in the message allocator until we copy it
        // below. Copying it here cannot come out larger than it already
        // is, since it was itself produced by a copy.
        self.gc_check(msg.size, &mut []);

        // The string table is shared with the collector, which sizes it
        // for the whole heap. Drop it if it has grown past what a message
        // needs, rather than keeping it around at that size.
        if self.str_table.capacity() > 1024 {
            self.str_table = StrTable::default();
        }

        // The message allocator holds nothing but messages waiting to be
        // taken, so the copy is free to leave forwarding addresses in it
        let mut str_table = std::mem::take(&mut self.str_table);
        let mut copier = Copier::new(&mut self.alloc, &mut str_table);
        let val = copier.forward(msg.msg);
        copier.run();
        self.str_table = str_table;

        val
    }

    /// Receive a message from the message queue
    /// This will block until a message is available
    pub fn recv(&mut self) -> Value
    {
        use crate::window::poll_ui_msg;

        // Call try_recv first, so that a message that is already waiting
        // is taken before we block
        if let Some(msg) = self.try_recv() {
            return msg;
        }

        if self.actor_id != 0 {
            let msg = self.queue_rx.recv().unwrap();
            return self.take_msg(msg);
        }

        // Actor 0 (the main actor) may need to poll for UI events
        loop {
            // Poll for UI messages. These are built directly in this
            // actor's heap, so they need no copying.
            let ui_msg = poll_ui_msg(self);
            if let Some(msg) = ui_msg {
                return msg;
            }

            // Block on the message queue for up to 8ms
            let msg = self.queue_rx.recv_timeout(Duration::from_millis(8));

            if let Ok(msg) = msg {
                return self.take_msg(msg);
            }
        }
    }

    /// Try to receive a message from the message queue
    /// This function will not block if no message is available
    pub fn try_recv(&mut self) -> Option<Value>
    {
        use crate::window::poll_ui_msg;

        // Actor 0 (the main actor) needs to poll for UI events
        if self.actor_id == 0 {
            let ui_msg = poll_ui_msg(self);
            if let Some(msg) = ui_msg {
                return Some(msg);
            }
        }

        // Take a message off the queue. This needs no lock on the message
        // allocator: the sender published the message through the channel,
        // and the buffer is only ever reset below, when the queue is known
        // to be empty.
        if let Ok(msg) = self.queue_rx.try_recv() {
            return Some(self.take_msg(msg));
        }

        // The queue is empty, and every message we received has already
        // been copied into our own heap, so the buffer holds nothing but
        // garbage and can simply be reset.
        //
        // Senders hold the buffer's lock across their channel send, so an
        // empty queue while we hold that lock means nothing is in flight.
        // We use try_lock rather than lock because a sender blocked on a
        // full queue holds the lock, and only we can drain the queue to
        // release it.
        //
        // We reset it every time the queue drains rather than waiting for
        // it to fill up. Resetting is just an index, so doing it often is
        // free, and it keeps the buffer from filling while a sender is
        // mid-flight.
        let alloc_rc = self.msg_alloc.clone();

        if let Ok(mut msg_alloc) = alloc_rc.try_lock() {
            if msg_alloc.bytes_used() > 0 {
                let queued = self.queue_rx.try_recv();

                match queued {
                    Ok(msg) => {
                        drop(msg_alloc);
                        return Some(self.take_msg(msg));
                    }

                    Err(_) => {
                        // Nothing but the copier ever allocates in here,
                        // and it writes every byte of every block it
                        // copies, so this buffer never has to be zeroed.
                        msg_alloc.reset();

                        // Only give memory back after something genuinely
                        // large came through. Shrinking is an mmap call, so
                        // it must stay out of the steady state.
                        if msg_alloc.mem_size() > 4 * MSG_BACKLOG_LIMIT {
                            msg_alloc.shrink_to(MSG_INIT_SIZE);
                        }
                    }
                }
            }
        }

        // No message received
        None
    }

    /// Send a message to another actor
    pub fn send(&mut self, actor_id: u64, msg: Value) -> Result<(), ()>
    {
        // Lookup the queue endpoint in our local cache
        let mut actor_tx = self.actor_map.get(&actor_id);

        if actor_tx.is_none() {
            let vm = self.vm.lock().unwrap();

            let tx = vm.actor_txs.get(&actor_id);

            if tx.is_none() {
                return Err(());
            }

            self.actor_map.insert(actor_id, tx.unwrap().clone());
            actor_tx = self.actor_map.get(&actor_id);
        }

        // Take owned handles to the receiver so that we stop borrowing
        // ourselves, since the copy below needs our scratch buffers
        // Note: upgrading can fail if the receiving thread panics
        let actor_tx = actor_tx.unwrap();
        let sender = actor_tx.sender.clone();

        // Copy the message using the receiver's message allocator
        let alloc_rc = match actor_tx.msg_alloc.upgrade() {
            Some(rc) => rc,
            None => return Err(()),
        };
        // Wait if too many undrained messages have piled up. The receiver
        // resets the buffer once it has copied every message out, so this
        // makes progress as long as it is still running. Give up eventually
        // rather than spinning forever if it is not.
        let mut attempts = 0;

        let mut msg_alloc = loop {
            let msg_alloc = alloc_rc.lock().unwrap();

            if msg_alloc.bytes_used() <= MSG_BACKLOG_LIMIT {
                break msg_alloc;
            }

            drop(msg_alloc);
            attempts += 1;

            if attempts > 1_000_000 {
                return Err(());
            }

            std::thread::yield_now();
        };

        let bytes_before = msg_alloc.bytes_used();

        // Unlike the other two copies, this one reads out of our own live
        // heap, so the forwarding addresses it leaves behind have to be
        // taken back out afterwards.
        let mut str_table = std::mem::take(&mut self.str_table);
        let mut undo_log = std::mem::take(&mut self.undo_log);

        let mut copier = Copier::with_undo(
            &mut msg_alloc,
            &mut str_table,
            &mut undo_log
        );
        let msg = copier.forward(msg);
        copier.run();

        undo_forwarding(&mut undo_log);
        self.str_table = str_table;
        self.undo_log = undo_log;

        let size = msg_alloc.bytes_used() - bytes_before;

        // Queue the message while still holding the message allocator
        // lock. That way the receiver never observes an empty queue while
        // a message is sitting unqueued in its buffer, which is what makes
        // it safe for the receiver to reset the buffer.
        let res = sender.send(Message { sender: self.actor_id, msg, size });
        drop(msg_alloc);

        match res {
            Ok(_) => Ok(()),
            Err(_) => Err(()),
        }
    }

    /// Get the number of parameters a function takes, without
    /// having to compile it first
    pub fn get_num_params(&self, fun_id: FunId) -> usize
    {
        let vm = self.vm.lock().unwrap();
        vm.prog.funs[&fun_id].params.len()
    }

    /// Emit one compiled instruction, tagging it with the source position
    /// it was generated from. This is the only place instructions are
    /// appended, which is what keeps the position array the same length
    /// as the instruction array
    pub(crate) fn push_insn(&mut self, insn: Insn, pos: SrcPos)
    {
        self.insns.push(insn);
        self.insn_pos.push(pos);
    }

    /// Source position an instruction was generated from
    pub(crate) fn insn_pos(&self, pc: usize) -> Option<SrcPos>
    {
        self.insn_pos.get(pc).copied()
    }

    /// Get a compiled function entry for a given function id.
    ///
    /// Compiles the function, if it has not been compiled yet.
    /// Compiling allocates the names and literals the function needs, so
    /// this can collect. That makes it a safepoint: callers must hold no
    /// heap value across it that the collector cannot reach.
    #[inline]
    fn get_compiled_fun(&mut self, fun: &mut Value) -> CompiledFun
    {
        // A closure compiles as the function it closes over
        let fun_id = fun.to_fun_id().expect("function value");

        if let Some(entry) = self.funs.get(&fun_id) {
            return *entry;
        }

        self.compile_fun(fun_id, fun)
    }

    /// Compile a function that has not been compiled yet. Kept out of
    /// line so that calling an already compiled function, which is the
    /// common case, stays a lookup and nothing more.
    #[cold]
    #[inline(never)]
    fn compile_fun(&mut self, fun_id: FunId, fun: &mut Value) -> CompiledFun
    {
        // The callee itself may be a closure that only the caller holds,
        // which the collection below would leave behind. Park it on the
        // stack, which the collector walks and updates, for as long as
        // compiling takes.
        self.stack.push(*fun);

        // Borrow the function from the VM and compile it. The handle is
        // cloned so that the lock does not borrow the actor, which
        // compiling needs to itself in order to make room as it goes.
        let vm = self.vm.clone();
        let vm = vm.lock().unwrap();
        let entry = vm.prog.funs[&fun_id].gen_code(self, &vm.prog).unwrap();
        self.funs.insert(fun_id, entry);

        *fun = self.stack.pop().unwrap();

        // Return the compiled function entry
        entry
    }

    /// Cache a copy of a class in this actor, copying it from the parent
    /// VM the first time it is asked for. Splitting this out from
    /// `with_class` lets a caller borrow the class alongside something
    /// else the actor owns, such as an interned name
    fn load_class(&mut self, class_id: ClassId)
    {
        if !self.classes.contains_key(&class_id) {
            self.copy_class(class_id);
        }
    }

    /// Copy a class out of the parent VM. This locks the VM and clones,
    /// and happens once per class, so it is kept out of line rather than
    /// inlined into the interpreter at every site that touches a class
    #[cold]
    #[inline(never)]
    fn copy_class(&mut self, class_id: ClassId)
    {
        // Borrow the VM and clone the class
        let vm = self.vm.lock().unwrap();

        // Class ids come from the compiler and from the runtime itself,
        // so a missing class means we are at fault, not the running program
        let class = match vm.prog.classes.get(&class_id) {
            Some(class) => class.clone(),
            None => panic!("internal error: could not find class with id={:?}", class_id),
        };
        drop(vm);

        self.classes.insert(class_id, class);
    }

    /// Compute something requiring access to a class, lazily
    /// copying the class from the parent VM as needed
    pub fn with_class<F, T>(&mut self, class_id: ClassId, f: F) -> T
    where F: FnOnce(&Class) -> T
    {
        self.load_class(class_id);
        f(&self.classes[&class_id])
    }

    /// Disassemble a function value, compiling it first if it has not run
    /// yet. What comes back reflects any rewriting the sites in it have
    /// done, so a function dumped after it has been called shows the
    /// forms it settled on
    pub fn dump_fun_bytecode(&mut self, fun: Value) -> Result<String, String>
    {
        let fun_id = match fun.to_fun_id() {
            Some(fun_id) => fun_id,
            None => return Err(format!("expected a function value but got {:?}", fun)),
        };

        // Compiling can collect, so the callee is held where the
        // collector can see it
        let mut fun = fun;
        let entry = self.get_compiled_fun(&mut fun);

        let name = {
            let vm = self.vm.lock().unwrap();
            let fun = &vm.prog.funs[&fun_id];

            if fun.class_id != ClassId::default() {
                format!("{}.{}", vm.prog.classes[&fun.class_id].name, fun.name)
            } else {
                fun.name.clone()
            }
        };

        Ok(self.dump_bytecode(&name, &entry))
    }

    /// Disassemble one compiled function.
    ///
    /// The instruction's own formatting prints the operands, so this adds
    /// what they cannot say on their own: what a cache index or constant
    /// slot refers to, and where a branch actually lands
    pub fn dump_bytecode(&self, name: &str, fun: &CompiledFun) -> String
    {
        use std::fmt::Write;

        let mut out = String::new();

        writeln!(
            out,
            "fun {}: {} param(s), {} register frame, {} instruction(s)",
            name,
            fun.num_params,
            fun.frame_size,
            fun.end_pc - fun.entry_pc,
        ).unwrap();

        for pc in fun.entry_pc..fun.end_pc {
            let insn = self.insns[pc];

            // Offsets are printed relative to the function's entry, so
            // that a dump reads the same wherever the function landed
            write!(out, "  {:>4}  {}", pc - fun.entry_pc, insn).unwrap();

            if let Some(note) = self.insn_note(insn, pc, fun.entry_pc) {
                write!(out, "  ; {}", note).unwrap();
            }

            out.push('\n');
        }

        // Print catch handler ranges relative to the function's entry
        let handlers = &self.catch_handlers[fun.catch_start..fun.catch_start + fun.catch_len];
        for h in handlers {
            let start = h.start_pc - fun.entry_pc;
            let end = h.end_pc - fun.entry_pc;
            let target = h.handler_pc - fun.entry_pc;
            match h.catch_reg {
                Some(reg) => writeln!(out, "  catch {}..{} -> {} (r{})", start, end, target, reg).unwrap(),
                None => writeln!(out, "  catch {}..{} -> {}", start, end, target).unwrap(),
            }
        }

        out
    }

    /// What an instruction refers to through a side table, for the
    /// disassembly to spell out
    fn insn_note(&self, insn: Insn, pc: usize, entry_pc: usize) -> Option<String>
    {
        // A branch displacement counts from the instruction after it
        if let Some(disp) = insn.branch_disp() {
            let target = (pc as i64) + 1 + (disp as i64) - (entry_pc as i64);
            return Some(format!("-> {}", target));
        }

        match insn.opcode() {
            // The immediate is the tagged word, not the number the source
            // wrote, so the value it stands for is worth spelling out
            Opcode::load_imm40 => {
                let imm = insns::load_imm40::decode(insn).imm;
                Some(format!("{:?}", Value::from_raw_bits(imm as u64)))
            }

            Opcode::ret_imm40 => {
                let imm = insns::ret_imm40::decode(insn).imm;
                Some(format!("{:?}", Value::from_raw_bits(imm as u64)))
            }

            Opcode::rshift_mask => {
                let opnds = insns::rshift_mask::decode(insn);
                Some(format!(">> {} & {:#x}", opnds.shift, ((1i64 << opnds.len) - 1) << opnds.lo))
            }

            Opcode::bit_and_mask => {
                let opnds = insns::bit_and_mask::decode(insn);
                Some(format!("& {:#x}", ((1i64 << opnds.len) - 1) << opnds.lo))
            }

            Opcode::load_const => {
                let slot = insns::load_const::decode(insn).slot;
                Some(format!("{:?}", self.consts[slot as usize]))
            }

            Opcode::get_field => {
                let cache = insns::get_field::decode(insn).cache;
                Some(format!(".{}", self.name_str(self.prop_caches[cache as usize].name)))
            }

            Opcode::set_field => {
                let cache = insns::set_field::decode(insn).cache;
                Some(format!(".{}", self.name_str(self.prop_caches[cache as usize].name)))
            }

            Opcode::call_method | Opcode::call_method_host => {
                let cache = match insn.opcode() {
                    Opcode::call_method => insns::call_method::decode(insn).cache,
                    _ => insns::call_method_host::decode(insn).cache,
                };
                Some(format!(".{}()", self.name_str(self.call_caches[cache as usize].name)))
            }

            Opcode::call_host => {
                let id = insns::call_host::decode(insn).host_fn;
                Some(format!("${}", HostFnId::from_index(id).get().name))
            }

            Opcode::call_pc => {
                let cache = insns::call_pc::decode(insn).cache;
                let fun_id = self.call_caches[cache as usize].fun_id;
                let vm = self.vm.lock().unwrap();
                Some(format!("{}()", vm.prog.funs[&fun_id].name))
            }

            Opcode::call_direct => {
                let fun_id = insns::call_direct::decode(insn).fun;
                let vm = self.vm.lock().unwrap();
                let fun_id = FunId::from(fun_id as usize);
                Some(format!("{}()", vm.prog.funs[&fun_id].name))
            }

            _ => None
        }
    }

    /// Add slots for globals declared since this actor was created
    pub fn grow_globals(&mut self)
    {
        let num_globals = self.vm.lock().unwrap().prog.num_globals as usize;
        assert!(num_globals >= self.globals.len());
        self.globals.resize(num_globals, Value::UNDEF);
    }

    /// Value a global holds right now, or `None` if it has not been
    /// initialized. Codegen reads immutable globals through this: it runs
    /// when a function is first called, by which point the unit that sets
    /// them has usually run
    pub fn global_value(&self, idx: u32) -> Option<Value>
    {
        let val = *self.globals.get(idx as usize)?;

        if val.is_undef() { None } else { Some(val) }
    }

    /// Text of an interned field or method name
    pub fn name_str(&self, name: NameId) -> &str
    {
        &self.names[name as usize]
    }

    /// Get the slot index for a field named by an interned name
    fn get_slot_idx_of(&mut self, class_id: ClassId, name: NameId) -> Option<usize>
    {
        self.load_class(class_id);
        self.classes[&class_id].fields.get(self.name_str(name)).copied()
    }

    /// Get the function id of a method named by an interned name
    fn get_method_of(&mut self, class_id: ClassId, name: NameId) -> Option<FunId>
    {
        self.load_class(class_id);
        self.classes[&class_id].methods.get(self.name_str(name)).copied()
    }

    /// Resolve a field read the cached path did not handle: a dict, an
    /// array, a string, or an object of a class this site has not seen.
    /// Kept out of line so that the interpreter loop carries only the
    /// cached case
    #[cold]
    #[inline(never)]
    fn get_field_slow(&mut self, obj: Value, cache: u32) -> HostResult
    {
        let name = self.prop_caches[cache as usize].name;

        if !obj.is_heap() {
            error!("get_field on non-object value {:?}", obj);
        }

        // The block header says what the value points at, so one load
        // and one switch settle the type
        match obj.heap_tag() {
            Tag::Object => {
                let o = obj.as_obj();

                let slot_idx = match self.get_slot_idx_of(o.class_id(), name) {
                    Some(slot_idx) => slot_idx,
                    None => {
                        let class_name = self.get_class_name(o.class_id());
                        let field_names = self.get_field_names(o.class_id());
                        error!(
                            "class `{}` has no field `{}`, known fields are: {}",
                            class_name,
                            self.name_str(name),
                            field_names,
                        );
                    }
                };

                // Update the cache
                let entry = &mut self.prop_caches[cache as usize];
                entry.key = Header::object_key(usize::from(o.class_id()));
                entry.slot_idx = slot_idx as u32;

                let val = o.get(slot_idx);

                if val.is_undef() {
                    error!("object field not initialized `{}`", self.name_str(name));
                }

                val.into()
            }

            Tag::Dict => {
                let key = self.name_str(name);

                if key == "len" {
                    return Value::fixnum(obj.as_dict().len() as i64).into();
                }

                match obj.as_dict().get(self.name_strs[name as usize]) {
                    Some(v) => v.into(),
                    None => HostResult::err(format!("key '{}' not found in dict", key))
                }
            }

            Tag::Array => {
                match self.name_str(name) {
                    "len" => Value::fixnum(obj.as_arr().len() as i64).into(),
                    _ => HostResult::err("field not found on array".to_string())
                }
            }

            Tag::ByteArray => {
                match self.name_str(name) {
                    "len" => Value::fixnum(obj.as_ba().num_bytes() as i64).into(),
                    _ => HostResult::err("field not found on bytearray".to_string())
                }
            }

            Tag::Str => {
                match self.name_str(name) {
                    "len" => Value::fixnum(obj.as_str().len() as i64).into(),
                    _ => HostResult::err("field not found on string".to_string())
                }
            }

            _ => HostResult::err(format!("get_field on non-object value {:?}", obj))
        }
    }

    /// Resolve a field write the cached path did not handle: a dict, or
    /// an object of a class this site has not seen. A write produces no
    /// value of its own, so it reports success as nil
    #[cold]
    #[inline(never)]
    fn set_field_slow(&mut self, mut obj: Value, mut val: Value, cache: u32)
        -> HostResult
    {
        let name = self.prop_caches[cache as usize].name;

        if let Some(o) = obj.to_obj() {
            let slot_idx = match self.get_slot_idx_of(o.class_id(), name) {
                Some(slot_idx) => slot_idx,
                None => {
                    let class_name = self.get_class_name(o.class_id());
                    let field_names = self.get_field_names(o.class_id());
                    error!(
                        "class `{}` has no field `{}`, known fields are: {}",
                        class_name,
                        self.name_str(name),
                        field_names,
                    );
                }
            };

            // Update the cache
            let entry = &mut self.prop_caches[cache as usize];
            entry.key = Header::object_key(usize::from(o.class_id()));
            entry.slot_idx = slot_idx as u32;

            o.set(slot_idx, val);
            return Value::NIL.into();
        }

        if obj.is_dict() {
            let alloc_size = obj.as_dict().will_allocate();
            self.gc_check(alloc_size, &mut [&mut obj, &mut val]);

            // Read after the check: the collector moves the interned
            // name along with everything else
            let key = self.name_strs[name as usize];
            obj.as_dict().set(key, val, &mut self.alloc);
            return Value::NIL.into();
        }

        error!("set_field on non-object/dict value")
    }

    /// Create a cache entry for a field access site
    pub fn new_prop_cache(&mut self, name: &str) -> u32
    {
        let name = self.intern_name(name);

        // No live header has bit 0 clear, so a zero key never matches
        // and a fresh site always misses
        self.prop_caches.push(PropCache {
            name,
            key: 0,
            slot_idx: 0,
        });

        (self.prop_caches.len() - 1) as u32
    }

    /// Create a cache entry for a call site
    pub fn new_call_cache(&mut self, name: &str) -> u32
    {
        let name = if name.is_empty() { 0 } else { self.intern_name(name) };

        self.new_call_cache_entry(CallCache {
            name,
            ..CallCache::default()
        })
    }

    /// Add a call cache entry and return its index. A site that is
    /// rewritten into a cached form allocates its entry the first time it
    /// runs, which happens once
    fn new_call_cache_entry(&mut self, cache: CallCache) -> u32
    {
        self.call_caches.push(cache);
        (self.call_caches.len() - 1) as u32
    }

    /// Add a constant to this actor's pool and return its index. The
    /// pool holds the heap constants the code refers to, along with the
    /// immediates too wide to sit in an instruction. It is a GC root, so
    /// a constant is safe to hold from the moment it lands here
    pub fn push_const(&mut self, val: Value) -> u32
    {
        // The same constant written twice can share one slot, which keeps
        // the pool dense for both the collector and the cache
        let shareable = !val.is_heap();

        if shareable {
            if let Some(idx) = self.const_idxs.get(&val.raw_bits()) {
                return *idx;
            }
        }

        self.consts.push(val);
        let idx = (self.consts.len() - 1) as u32;

        if shareable {
            self.const_idxs.insert(val.raw_bits(), idx);
        }

        idx
    }

    /// Intern a field or method name. The heap string a name needs as a
    /// dict key is allocated once, when the name is first seen, and is
    /// rooted from then on
    pub fn intern_name(&mut self, name: &str) -> NameId
    {
        if let Some(id) = self.name_ids.get(name) {
            return *id;
        }

        self.gc_check(Str::alloc_size(name.len()), &mut []);
        let val = Str::new(name, &mut self.alloc);

        let id = self.names.len() as NameId;
        self.names.push(name.to_string());
        self.name_ids.insert(name.to_string(), id);
        self.name_strs.push(val);
        id
    }

    /// Check if a class is the same as, or a descendant of, another class
    #[inline(never)]
    fn is_subclass(&mut self, mut class_id: ClassId, ancestor_id: ClassId) -> bool
    {
        while class_id != ClassId::default() {
            if class_id == ancestor_id {
                return true;
            }
            class_id = self.with_class(class_id, |c| c.parent_id);
        }
        false
    }

    /// Get the class name for a given class
    pub fn get_class_name(&mut self, class_id: ClassId) -> String
    {
        self.with_class(class_id, |c| c.name.clone())
    }

    /// Get the number of slots for a given class
    pub fn get_num_slots(&mut self, class_id: ClassId) -> usize
    {
        self.with_class(class_id, |c| c.fields.len())
    }

    /// Get the slot index for a given field of a given class
    /// Returns `None` if the class has no such field
    pub fn get_slot_idx(&mut self, class_id: ClassId, field_name: &str) -> Option<usize>
    {
        self.with_class(class_id, |c| c.fields.get(field_name).copied())
    }

    /// List the field names of a class, for error reporting
    fn get_field_names(&mut self, class_id: ClassId) -> String
    {
        self.with_class(class_id, |c| {
            let mut names: Vec<&str> = c.fields.keys().map(|s| s.as_str()).collect();
            names.sort();
            names.join(", ")
        })
    }

    // Get the function id for a given method of a given class
    pub fn get_method(&mut self, class_id: ClassId, method_name: &str) -> Option<FunId>
    {
        self.with_class(class_id, |c| c.methods.get(method_name).copied())
    }

    /// Allocate an object of a given class
    /// Note that this won't call the constructor if present
    pub fn alloc_obj(&mut self, class_id: ClassId) -> Value
    {
        let num_slots = self.get_num_slots(class_id);

        self.gc_check(
            Object::alloc_size(num_slots),
            &mut []
        );

        Object::new(class_id, num_slots, &mut self.alloc)
    }

    /// Set the value of an object field on an object the runtime itself
    /// allocated, e.g. a UI event. The class and its fields are known here,
    /// so a failure means the runtime is at fault, not the running program.
    pub fn set_field(&mut self, obj: Value, field_name: &str, val: Value)
    {
        let obj = match obj.to_obj() {
            Some(obj) => obj,
            None => panic!("internal error: set_field on non-object value {:?}", obj)
        };

        match self.get_slot_idx(obj.class_id(), field_name) {
            Some(slot_idx) => obj.set(slot_idx, val),
            None => panic!(
                "internal error: no field `{}` on class `{}`",
                field_name,
                self.get_class_name(obj.class_id())
            )
        }
    }

    /// Allocate/intern a constant string used by the runtime
    /// or present as a constant in the program
    pub fn intern_str(&mut self, str_const: &str) -> Value
    {
        self.gc_check(
            Str::alloc_size(str_const.len()),
            &mut []
        );

        // Note: for now this doesn't do interning but we
        // may choose to add this optimization later
        Str::new(str_const, &mut self.alloc)
    }

    /// Perform a garbage collection cycle
    #[cold]
    #[inline(never)]
    pub fn gc_collect(&mut self, bytes_needed: usize, extra_roots: &mut [&mut Value])
    {
        // Collections can happen many times a second, so the reporting here,
        // its argument formatting, and the timing it needs all compile out
        // unless the `log_gc` feature is enabled.
        #[cfg(feature = "log_gc")]
        println!("Running GC cycle, {} bytes free", self.alloc.bytes_free());

        #[cfg(feature = "log_gc")]
        let start_time = std::time::Instant::now();

        // How big to make the to-space. A block costs its header plus its
        // own rounded size and nothing else, and each one is copied at
        // most once, so the copy can never come out larger than what it
        // copies. That makes what the copy needs exactly the bytes in use
        // plus what the allocation waiting on us wants.
        //
        // The heap is also sized from the live data below, and it has to
        // be grown for that here rather than after the fact, so take
        // whichever of the two is larger.
        let used_bytes = self.alloc.bytes_used();
        let to_space_bytes = std::cmp::max(
            ((used_bytes + bytes_needed) * 3) / 2,
            INIT_SIZE,
        );

        // Get an allocator to copy the data into. It still holds whatever
        // it had when it was last a heap, and its allocation point is the
        // high water mark of that: everything past it was never written
        // and is still zero. The copy overwrites every byte of what it
        // allocates, so only the rest has to be cleared, once we know how
        // far the copy got.
        let mut dst_alloc = match self.to_space.take() {
            Some(alloc) => alloc,
            None => Alloc::new()
        };
        let dirty_bytes = dst_alloc.bytes_used();

        // The to-space has to be empty for its reservation to be replaced
        dst_alloc.reset();
        dst_alloc.grow_reserve(to_space_bytes);

        // A replaced reservation is freshly mapped, so nothing in it is
        // stale any more. Growing only ever commits zeroed pages.
        let dirty_bytes = std::cmp::min(dirty_bytes, dst_alloc.mem_size());
        dst_alloc.grow(to_space_bytes);

        // Copy the roots into the new allocator, then everything they
        // reach. The from-space is discarded below, so the copier is free
        // to leave forwarding addresses behind in it.
        //
        // Roots are updated in place as they are forwarded, so unlike a
        // copy through a translation map this needs no second pass.
        let mut str_table = std::mem::take(&mut self.str_table);
        {
            let mut copier = Copier::new(&mut dst_alloc, &mut str_table);

            // Global variables
            for val in &mut self.globals {
                *val = copier.forward(*val);
            }

            // Values on the stack
            for val in &mut self.stack {
                *val = copier.forward(*val);
            }

            // Closures in the stack frames
            for frame in &mut self.frames {
                frame.fun = copier.forward(frame.fun);
            }

            // Constants and interned names the compiled code refers to.
            // Instructions index into these, so the instruction stream
            // itself holds nothing the collector has to look at
            for val in &mut self.consts {
                *val = copier.forward(*val);
            }
            for val in &mut self.name_strs {
                *val = copier.forward(*val);
            }

            // Extra roots supplied by the user
            for val in extra_roots {
                **val = copier.forward(**val);
            }

            // Sized as above, this cannot run out of space
            copier.run();

            #[cfg(feature = "log_gc")]
            println!(
                "GC copied {} blocks, {} bytes",
                thousands_sep(copier.num_blocks()),
                thousands_sep(dst_alloc.bytes_used()),
            );
        }
        self.str_table = str_table;

        // Size the heap from the live data we just measured, rather than
        // guessing from the old heap size. This lets the heap shrink again
        // when a program's live set gets smaller.
        let live_bytes = dst_alloc.bytes_used();
        let new_mem_size = std::cmp::max(
            ((live_bytes + bytes_needed) * 3) / 2,
            INIT_SIZE,
        );
        dst_alloc.shrink_to(new_mem_size);

        // Clear what the copy did not overwrite, so that the mutator
        // still allocates out of zeroed memory. Shrinking above released
        // its pages, which come back zeroed, so only what is left of the
        // old high water mark is worth touching.
        dst_alloc.zero_up_to(dirty_bytes);

        #[cfg(feature = "log_gc")]
        println!(
            "Heap size now {} bytes ({}% free)",
            thousands_sep(dst_alloc.mem_size()),
            100 * dst_alloc.bytes_free() / dst_alloc.mem_size(),
        );

        // Swap the old and new allocators. The from-space is left as it
        // is: keeping its allocation point is what tells the next cycle
        // how much of it holds stale bytes.
        std::mem::swap(&mut self.alloc, &mut dst_alloc);
        self.to_space = Some(dst_alloc);

        #[cfg(feature = "verify_gc")]
        crate::gc::verify_heap(&self.alloc);

        #[cfg(feature = "log_gc")]
        println!("GC time: {:.3} ms", start_time.elapsed().as_secs_f64() * 1000.0);
    }

    /// Ensure that at least bytes_needed of free space are available in the
    /// allocator. If the memory is not available, perform GC.
    pub fn gc_check(&mut self, bytes_needed: usize, extra_roots: &mut [&mut Value])
    {
        // Add some extra bytes for alignment
        let bytes_needed = bytes_needed + 16;

        if self.alloc.bytes_free() >= bytes_needed {
            return;
        }

        self.gc_collect(bytes_needed, extra_roots);
    }

    /// Wrap an integer in a value, boxing it if it is too large to be
    /// a fixnum. Boxing allocates, so this may collect.
    #[inline(always)]
    pub fn int64(&mut self, val: i64) -> Value
    {
        match Value::try_fixnum(val) {
            Some(v) => v,
            None => self.box_int64(val),
        }
    }

    #[cold]
    #[inline(never)]
    fn box_int64(&mut self, val: i64) -> Value
    {
        self.gc_check(HEADER_SIZE + size_of::<i64>(), &mut []);
        self.alloc.heap_int64(val)
    }

    /// Wrap a double in a value, boxing it if it has no inline encoding
    #[inline(always)]
    pub fn float64(&mut self, val: f64) -> Value
    {
        match Value::try_flonum(val) {
            Some(v) => v,
            None => self.box_float64(val),
        }
    }

    #[cold]
    #[inline(never)]
    fn box_float64(&mut self, val: f64) -> Value
    {
        self.gc_check(HEADER_SIZE + size_of::<f64>(), &mut []);
        self.alloc.heap_float64(val)
    }

    /// Slow path for `add`: anything the fixnum fast path leaves over,
    /// which is boxed integers, floats and string concatenation
    #[cold]
    #[inline(never)]
    fn add_slow(&mut self, mut v0: Value, mut v1: Value) -> HostResult
    {
        if let (Some(a), Some(b)) = (v0.to_i64(), v1.to_i64()) {
            return match a.checked_add(b) {
                Some(r) => self.int64(r).into(),
                None => HostResult::err(int_op_error("add", b)),
            };
        }

        if v0.is_num() && v1.is_num() {
            let r = v0.num_as_f64() + v1.num_as_f64();
            return self.float64(r).into();
        }

        if v0.is_string() && v1.is_string() {
            let len = v0.as_string().len() + v1.as_string().len();

            // The operands are only reachable through us here, so they
            // have to be handed to the collector as roots
            self.gc_check(Str::alloc_size(len), &mut [&mut v0, &mut v1]);

            let cat = v0.as_str().to_owned() + v1.as_str();
            return Str::new(&cat, &mut self.alloc).into();
        }

        error!("unsupported operand types for add: {:?} and {:?}", v0, v1)
    }

    /// Division always produces a float, whatever the operand types
    #[cold]
    #[inline(never)]
    fn div_num(&mut self, v0: Value, v1: Value) -> HostResult
    {
        if v0.is_num() && v1.is_num() {
            let r = v0.num_as_f64() / v1.num_as_f64();
            return self.float64(r).into();
        }

        error!("unsupported operand types for div: {:?} and {:?}", v0, v1)
    }

    num_slow_path!(sub_slow, "sub", checked_sub, -);
    num_slow_path!(mul_slow, "mul", checked_mul, *);
    num_slow_path!(modulo_slow, "modulo", checked_rem, %);

    int_slow_path!(bit_and_slow, "bit_and", |a: i64, b: i64| Ok(a & b));
    int_slow_path!(bit_or_slow, "bit_or", |a: i64, b: i64| Ok(a | b));
    int_slow_path!(bit_xor_slow, "bit_xor", |a: i64, b: i64| Ok(a ^ b));
    int_slow_path!(lshift_slow, "lshift", |a: i64, b: i64| shift_amount("lshift", b).map(|b| a << b));
    int_slow_path!(rshift_slow, "rshift", |a: i64, b: i64| shift_amount("rshift", b).map(|b| a >> b));

    /// Call a host function, checking that it takes the number of
    /// arguments the call site passes. Only the dynamic method lookup
    /// comes through here: it is the one path that picks the callee at
    /// run time, so it is the one place the count is still unknown.
    #[inline(never)]
    fn call_host(&mut self, host_fn: &HostFn, base_reg: usize, argc: usize) -> HostResult
    {
        if host_fn.num_params() != argc {
            error!(
                "incorrect argument count for host function `{}`, got {}, expected {}",
                host_fn.name,
                argc,
                host_fn.num_params()
            );
        }

        self.call_host_unchecked(host_fn, base_reg, argc)
    }

    /// Call a host function whose arity already matches. Its arguments sit
    /// in consecutive registers starting at `base_reg`, and the value it
    /// returns is written back over the first of them, which is where a
    /// call leaves its result.
    ///
    /// Two things are taken on trust. The arity is checked when the
    /// program is compiled for a direct call, and by `call_method` for a
    /// guarded one, which only patches a site after a call that matched.
    /// The registers are in bounds because codegen sizes every frame to
    /// cover the ones its function uses, which is the same premise
    /// `get_reg!` and `set_reg!` rest on.
    ///
    /// The result is handed back as well as written, so that a caller has
    /// only to test it for failure.
    ///
    /// Kept out of line so its arity dispatch doesn't bloat the interpreter loop
    #[inline(never)]
    fn call_host_unchecked(&mut self, host_fn: &HostFn, base_reg: usize, argc: usize) -> HostResult
    {
        debug_assert_eq!(host_fn.num_params(), argc);
        debug_assert!(base_reg + argc <= self.stack.len());

        // Every argument is read before the host function runs, so no
        // collection it triggers can happen part way through reading them.
        // Indexing off one pointer avoids an overflow check per argument.
        let args = unsafe { self.stack.as_ptr().add(base_reg) };
        macro_rules! arg {
            ($idx: expr) => { unsafe { *args.add($idx) } }
        }

        let result = match host_fn.f
        {
            FnPtr::Fn0(fun) => {
                fun(self)
            }

            FnPtr::Fn1(fun) => {
                let a0 = arg!(0);
                fun(self, a0)
            }

            FnPtr::Fn2(fun) => {
                let (a0, a1) = (arg!(0), arg!(1));
                fun(self, a0, a1)
            }

            FnPtr::Fn3(fun) => {
                let (a0, a1, a2) = (arg!(0), arg!(1), arg!(2));
                fun(self, a0, a1, a2)
            }

            FnPtr::Fn4(fun) => {
                let (a0, a1, a2, a3) = (arg!(0), arg!(1), arg!(2), arg!(3));
                fun(self, a0, a1, a2, a3)
            }

            FnPtr::Fn5(fun) => {
                let (a0, a1, a2, a3, a4) = (arg!(0), arg!(1), arg!(2), arg!(3), arg!(4));
                fun(self, a0, a1, a2, a3, a4)
            }

            FnPtr::Fn7(fun) => {
                let (a0, a1, a2, a3, a4, a5, a6) = (arg!(0), arg!(1), arg!(2), arg!(3), arg!(4), arg!(5), arg!(6));
                fun(self, a0, a1, a2, a3, a4, a5, a6)
            }

            FnPtr::Fn8(fun) => {
                let (a0, a1, a2, a3, a4, a5, a6, a7) = (arg!(0), arg!(1), arg!(2), arg!(3), arg!(4), arg!(5), arg!(6), arg!(7));
                fun(self, a0, a1, a2, a3, a4, a5, a6, a7)
            }

        };

        if result.is_err() {
            return HostResult::err(format!(
                "error during call to host function `{}`:\n{}",
                host_fn.name,
                result.take_msg()
            ));
        }

        // A host function can collect, so the result is written back
        // by index rather than through a reference taken beforehand
        unsafe { *self.stack.get_unchecked_mut(base_reg) = result.value(); }
        result
    }

    /// Report a runtime error, printing the message along with a stack
    /// trace, then terminate the program. The instruction name is empty for
    /// errors that don't come from executing an instruction.
    ///
    /// Marked cold so that the error paths in the interpreter loop, which
    /// call this at many sites, stay out of the way of the hot code
    #[cold]
    #[inline(never)]
    fn report_error(&self, insn_name: &str, msg: &str, cur_pc: Option<usize>) -> !
    {
        eprintln!();

        if insn_name != "" {
            eprintln!("Runtime error while executing `{}` instruction:", insn_name);
        }

        // Print the error message to standard error, pointing at the
        // expression that failed rather than at the enclosing function
        match cur_pc.and_then(|pc| self.insn_pos(pc)) {
            Some(pos) => eprintln!("{}: {}", pos, msg),
            None => eprintln!("{}", msg),
        }

        eprintln!();

        // For each stack frame, from top to bottom. The frame's own
        // program counter is not on the frame: the innermost one is
        // executing `cur_pc`, and an outer one is stopped at the call
        // that pushed the frame above it, one instruction before the
        // return address that frame recorded
        let frames = self.frames.clone();

        for (idx, frame) in frames.iter().enumerate().rev() {
            // Deep stacks only show the frames nearest the top and bottom
            let from_top = frames.len() - 1 - idx;
            if from_top >= BACKTRACE_TOP && idx >= BACKTRACE_BOTTOM {
                if from_top == BACKTRACE_TOP {
                    let num_omitted = frames.len() - BACKTRACE_TOP - BACKTRACE_BOTTOM;
                    eprintln!("... {} frames omitted ...", num_omitted);
                }
                continue;
            }

            let cur_pc = match frames.get(idx + 1) {
                Some(callee) => callee.ret_addr.checked_sub(1),
                None => cur_pc,
            };

            // A frame we can't identify shouldn't keep us from
            // reporting the error that got us here
            let fun_id = match frame.fun.to_fun_id() {
                Some(id) => id,
                None => {
                    eprintln!("<unknown function>");
                    continue;
                }
            };

            // Get the name of the function and its source position
            let vm = self.vm.lock().unwrap();
            let fun = &vm.prog.funs[&fun_id];
            let fun_name = format!("{}({})", fun.name, fun.params.join(", "));
            let fun_pos = fun.pos;
            let fun_class_id = fun.class_id;

            // If this is a method, prepend the class name
            let fun_name = if fun_class_id != ClassId::default() {
                let class_name = &vm.prog.classes[&fun_class_id].name;
                format!("{}.{}", class_name, fun_name)
            } else {
                fun_name
            };

            drop(vm);

            eprintln!("{}", fun_name);

            match cur_pc.and_then(|pc| self.insn_pos(pc)) {
                Some(pos) => eprintln!("  at {}", pos),
                None => eprintln!("  defined at {}", fun_pos),
            }
        }

        // Unit tests rely on main actor panics to check their diagnostics
        #[cfg(test)]
        if self.actor_id == 0 {
            panic!();
        }

        // An actor failing with an error should end the process,
        // because otherwise the error report can go unnoticed in the
        // console output, and other actors can hang waiting for messages
        // that will never arrive.
        std::process::exit(-1);
    }

    /// Walk the active call frames from top to bottom without mutating them,
    /// returning the frame index and innermost catch handler covering the throw
    #[cold]
    #[inline(never)]
    fn find_catch_handler(&self, throw_pc: usize) -> Option<(usize, CatchHandler)>
    {
        for idx in (0..self.frames.len()).rev() {
            // The top frame is executing `throw_pc`; outer frames are stopped
            // at the call instruction one slot before their callee's `ret_addr`
            let cur_pc = match self.frames.get(idx + 1) {
                Some(callee) => callee.ret_addr - 1,
                None => throw_pc,
            };

            let fun_id = self.frames[idx].fun.to_fun_id()?;
            let compiled = self.funs[&fun_id];
            if compiled.catch_len == 0 {
                continue;
            }

            let handlers = &self.catch_handlers[compiled.catch_start..compiled.catch_start + compiled.catch_len];
            for handler in handlers {
                if handler.start_pc <= cur_pc && cur_pc < handler.end_pc {
                    return Some((idx, *handler));
                }
            }
        }

        None
    }

    /// Allocate a runtime `Error` object with `msg`, `src_name`, `line_no`, and `col_no`
    #[cold]
    #[inline(never)]
    fn alloc_error(&mut self, msg: &str, err_pc: usize) -> Value
    {
        let num_slots = self.get_num_slots(ERROR_ID);
        let pos = self.insn_pos(err_pc);
        let src_name = pos.map(|p| p.get_src_name());

        let src_alloc = src_name.as_ref().map_or(0, |s| Str::alloc_size(s.len()));
        let need = Str::alloc_size(msg.len()) + src_alloc + Object::alloc_size(num_slots);
        self.gc_check(need, &mut []);

        let msg_val = Str::new(msg, &mut self.alloc);
        let src_val = match &src_name {
            Some(name) => Str::new(name, &mut self.alloc),
            None => Value::NIL,
        };
        let (line_val, col_val) = match pos {
            Some(pos) => (
                Value::fixnum(pos.line_no() as i64),
                Value::fixnum(pos.col_no() as i64),
            ),
            None => (Value::NIL, Value::NIL),
        };

        let obj = Object::new(ERROR_ID, num_slots, &mut self.alloc);
        self.set_field(obj, "msg", msg_val);
        self.set_field(obj, "src_name", src_val);
        self.set_field(obj, "line_no", line_val);
        self.set_field(obj, "col_no", col_val);
        obj
    }

    /// Report an uncaught thrown value along with the full active stack trace
    #[cold]
    #[inline(never)]
    fn report_uncaught_exception(&self, val: Value, throw_pc: usize) -> !
    {
        // Uncaught VM Error objects display their message directly
        if let Some(obj) = val.to_obj() {
            if obj.class_id() == ERROR_ID {
                if let Some(slot_idx) = self.classes.get(&ERROR_ID)
                    .and_then(|c| c.fields.get("msg").copied())
                {
                    if let Some(msg) = obj.get(slot_idx).to_str() {
                        self.report_error("", &format!("uncaught Error: {}", msg), Some(throw_pc));
                    }
                }
            }
        }

        let val_str = match val.type_of() {
            Type::String => val.as_str().to_string(),
            Type::Int64 => val.to_i64().unwrap().to_string(),
            Type::Float64 => val.to_f64().unwrap().to_string(),
            Type::Bool => val.as_bool().to_string(),
            Type::Nil => "nil".to_string(),
            _ => format!("{:?}", val),
        };

        self.report_error("", &format!("uncaught exception: {}", val_str), Some(throw_pc));
    }

    /// Unwind a runtime error to the innermost catch handler, returning the
    /// handler's `(bp, pc)`, or report the diagnostic with backtrace and exit.
    #[cold]
    #[inline(never)]
    fn unwind_error(
        &mut self,
        insn_name: &str,
        msg: &str,
        this_pc: usize,
        mut bp: usize,
    ) -> (usize, usize)
    {
        match self.find_catch_handler(this_pc) {
            Some((target_idx, handler)) => {
                while self.frames.len() - 1 > target_idx {
                    let frame = self.frames.pop().unwrap();
                    self.stack.resize(frame.prev_top, Value::FIXNUM_ZERO);
                    bp = frame.prev_bp;
                }

                let err_val = self.alloc_error(msg, this_pc);
                if let Some(reg) = handler.catch_reg {
                    self.stack[bp + reg as usize] = err_val;
                }

                (bp, handler.handler_pc)
            }

            None => {
                self.report_error(insn_name, msg, Some(this_pc));
            }
        }
    }

    /// Take the error message from a failed `HostResult` and unwind it out of line.
    #[cold]
    #[inline(never)]
    fn unwind_host_err(
        &mut self,
        insn_name: &str,
        res: HostResult,
        this_pc: usize,
        bp: usize,
    ) -> (usize, usize)
    {
        let msg = res.take_msg();
        self.unwind_error(insn_name, &msg, this_pc, bp)
    }

    /// Format an error message lazily out of line and unwind it, keeping
    /// `format!` and `String` drop glue out of `Actor::call`.
    #[cold]
    #[inline(never)]
    fn unwind_error_with<F: FnOnce() -> String>(
        &mut self,
        insn_name: &str,
        this_pc: usize,
        bp: usize,
        make_msg: F,
    ) -> (usize, usize)
    {
        let msg = make_msg();
        self.unwind_error(insn_name, &msg, this_pc, bp)
    }

    /// Out-of-bounds indexing error helper (keeps formatting out of `Actor::call`).
    #[cold]
    #[inline(never)]
    fn unwind_index_error(
        &mut self,
        insn_name: &str,
        type_name: &str,
        idx: Value,
        len: usize,
        this_pc: usize,
        bp: usize,
    ) -> (usize, usize)
    {
        let msg = format!("index {:?} out of bounds for {} of length {}", idx, type_name, len);
        self.unwind_error(insn_name, &msg, this_pc, bp)
    }

    /// Call and execute a function in this actor
    pub fn call(&mut self, fun: Value, args: &[Value]) -> Value
    {
        assert!(self.stack.len() == 0);
        assert!(self.frames.len() == 0);

        if fun.to_fun_id().is_none() {
            self.report_error("", &format!("expected function value but got {:?}", fun), None);
        }

        // The arguments become the first registers of the frame.
        // Compiling below can collect, and the stack is where the
        // collector looks for them.
        for arg in args {
            self.stack.push(*arg);
        }

        // Get a compiled address for this function
        let mut fun = fun;
        let fun_entry = self.get_compiled_fun(&mut fun);
        let mut pc = fun_entry.entry_pc;

        if args.len() != fun_entry.num_params {
            self.report_error("", &format!(
                "function takes {} argument(s) but was called with {}",
                fun_entry.num_params,
                args.len()
            ), None);
        }

        // Push a new stack frame
        self.frames.push(StackFrame {
            fun,
            prev_bp: usize::MAX,
            prev_top: 0,
            ret_addr: usize::MAX,
        });

        // The frame of the outermost call starts at the bottom of the stack
        let mut bp = 0;

        // Every register the frame covers has to hold a value the
        // collector can look at, so the ones past the arguments start nil
        self.stack.resize(fun_entry.frame_size, Value::NIL);

        // Read a register of the current frame. Codegen sizes every frame
        // to the registers its function uses, so the index is in bounds.
        macro_rules! get_reg {
            ($reg: expr) => {{
                let idx = bp + ($reg as usize);
                debug_assert!(idx < self.stack.len());
                unsafe { *self.stack.get_unchecked(idx) }
            }}
        }

        // Write a register of the current frame
        macro_rules! set_reg {
            ($reg: expr, $val: expr) => {{
                let idx = bp + ($reg as usize);
                let val = $val;
                debug_assert!(idx < self.stack.len());
                unsafe { *self.stack.get_unchecked_mut(idx) = val; }
            }}
        }

        macro_rules! set_reg_bool {
            ($reg: expr, $b: expr) => { set_reg!($reg, Value::bool_val($b)) }
        }

        // Take the value out of a `HostResult`, whether it came from a
        // slow path, a host call or a field access. Errors are unwound
        // out of line so `Actor::call` carries no `String` drop glue.
        macro_rules! unwrap_result {
            ($insn_name: literal, $res: expr) => {{
                let res = $res;

                if res.is_err() {
                    let (new_bp, new_pc) = self.unwind_host_err($insn_name, res, pc - 1, bp);
                    bp = new_bp;
                    pc = new_pc;
                    continue;
                }

                res.value()
            }}
        }

        // Arithmetic on the tagged words themselves. `$rhs` says how the
        // right operand enters: `raw` keeps its tag, which is what add
        // and sub want, and `as_fixnum` drops it, so that a product comes
        // out tagged exactly once.
        macro_rules! arith_insn {
            ($insn_word: expr, $insn: literal, $opnds: ident, $checked_op: ident, $rhs: ident, $float_op: path, $slow_path: ident) => {{
                let opnds = insns::$opnds::decode($insn_word);
                let v0 = get_reg!(opnds.a);
                let v1 = get_reg!(opnds.b);

                // A 64-bit overflow is exactly the case where the result
                // no longer fits in a fixnum
                if v0.is_fixnum() && v1.is_fixnum() {
                    if let Some(r) = (v0.raw_bits() as i64).$checked_op(v1.$rhs() as i64) {
                        set_reg!(opnds.dst, Value::from_raw_bits(r as u64));
                        continue;
                    }
                }

                if v0.is_flonum() && v1.is_flonum() {
                    let f = $float_op(v0.as_flonum(), v1.as_flonum());

                    if let Some(r) = Value::try_flonum(f) {
                        set_reg!(opnds.dst, r);
                        continue;
                    }
                }

                let r = unwrap_result!($insn, self.$slow_path(v0, v1));
                set_reg!(opnds.dst, r);
            }}
        }

        // Arithmetic against a fixnum immediate
        macro_rules! arith_imm_insn {
            ($insn_word: expr, $insn: literal, $opnds: ident, $checked_op: ident, $rhs: ident, $slow_path: ident) => {{
                let opnds = insns::$opnds::decode($insn_word);
                let v0 = get_reg!(opnds.a);

                // The immediate always fits a fixnum, so the tagged words
                // can be combined directly
                let cst = Value::fixnum(opnds.imm as i64);

                if v0.is_fixnum() {
                    if let Some(r) = (v0.raw_bits() as i64).$checked_op(cst.$rhs() as i64) {
                        set_reg!(opnds.dst, Value::from_raw_bits(r as u64));
                        continue;
                    }
                }

                let r = unwrap_result!($insn, self.$slow_path(v0, cst));
                set_reg!(opnds.dst, r);
            }}
        }

        // Bitwise ops. Fixnum tags are zero, so the op keeps them that
        // way and the result needs no retagging.
        macro_rules! bitop_insn {
            ($insn_word: expr, $insn: literal, $opnds: ident, $op: tt, $slow_path: ident) => {{
                let opnds = insns::$opnds::decode($insn_word);
                let v0 = get_reg!(opnds.a);
                let v1 = get_reg!(opnds.b);

                if v0.is_fixnum() && v1.is_fixnum() {
                    set_reg!(opnds.dst, Value::from_raw_bits(v0.raw_bits() $op v1.raw_bits()));
                    continue;
                }

                let r = unwrap_result!($insn, self.$slow_path(v0, v1));
                set_reg!(opnds.dst, r);
            }}
        }

        // Compare and branch. Tagged fixnums order like the integers they
        // hold, and inline doubles are decoded and compared directly.
        macro_rules! cmp_branch {
            ($insn_word: expr, $insn: literal, $opnds: ident, $op: tt, $slow_path: ident, $negate: literal) => {{
                let opnds = insns::$opnds::decode($insn_word);
                let v0 = get_reg!(opnds.a);
                let v1 = get_reg!(opnds.b);

                let taken = if v0.is_fixnum() && v1.is_fixnum() {
                    (v0.raw_bits() as i64) $op (v1.raw_bits() as i64)
                } else if v0.is_flonum() && v1.is_flonum() {
                    v0.as_flonum() $op v1.as_flonum()
                } else {
                    unwrap_result!($insn, $slow_path(v0, v1)).as_bool()
                };

                // `$negate` is a literal, so this settles at compile time
                if taken != $negate {
                    pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                }
            }}
        }

        // The same against an integer literal. The immediate is a fixnum
        // by construction, so the pair can only be two fixnums or a case
        // the slow path has to look at
        macro_rules! cmp_branch_imm {
            ($insn_word: expr, $insn: literal, $opnds: ident, $op: tt, $slow_path: ident, $negate: literal) => {{
                let opnds = insns::$opnds::decode($insn_word);
                let v0 = get_reg!(opnds.a);
                let v1 = Value::fixnum(opnds.imm as i64);

                let taken = if v0.is_fixnum() {
                    (v0.raw_bits() as i64) $op (v1.raw_bits() as i64)
                } else {
                    unwrap_result!($insn, $slow_path(v0, v1)).as_bool()
                };

                if taken != $negate {
                    pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                }
            }}
        }

        // Set up a new frame and jump into a callee. The callee's frame
        // starts at the caller's `start_reg`, which is where its
        // arguments already sit and where its return value will land.
        macro_rules! push_frame {
            ($fun_val: expr, $start_reg: expr, $entry_pc: expr, $frame_size: expr) => {{
                let new_bp = bp + ($start_reg as usize);
                let new_top = new_bp + ($frame_size as usize);

                // Codegen never sets a call up in r0, so every frame starts
                // above its caller's and this also bounds the frame count
                if new_top > STACK_LIMIT {
                    std::hint::cold_path();
                    error!("stack overflow, the call nesting is too deep");
                }

                self.frames.push(StackFrame {
                    fun: $fun_val,
                    prev_bp: bp,
                    prev_top: self.stack.len(),
                    ret_addr: pc,
                });

                bp = new_bp;
                pc = $entry_pc as usize;

                // Registers the callee has not written yet still have to
                // hold something the collector can look at. Filling with
                // zero rather than nil is measurably faster, and codegen
                // writes every register before it reads one, so nothing
                // but the collector ever sees these
                self.stack.resize(new_top, Value::FIXNUM_ZERO);
            }}
        }

        // Hand a value back to the caller and drop this frame. The
        // value goes to the callee's frame base, which is the register
        // the caller set the call up in
        macro_rules! do_return {
            ($val: expr) => {{
                let ret_val = $val;

                // If this is a top-level return
                if self.frames.len() == 1 {
                    self.stack.clear();
                    self.frames.clear();
                    return ret_val;
                }

                let frame = self.frames.pop().unwrap();
                self.stack[bp] = ret_val;

                // Restoring the caller's frame drops whatever the callee
                // used above it, and refills what it left short
                self.stack.resize(frame.prev_top, Value::FIXNUM_ZERO);

                bp = frame.prev_bp;
                pc = frame.ret_addr;
            }}
        }

        // Resolve a callee that is not statically known, checking its
        // argument count. This can compile the callee and therefore
        // collect, so the callee is held where the collector can see it.
        macro_rules! resolve_callee {
            ($fun_val: expr, $argc: expr) => {{
                let mut fun_val = $fun_val;

                let fun_id = match fun_val.to_fun_id() {
                    Some(id) => id,
                    None => error!("call to non-function value: `{:?}`", fun_val)
                };

                let entry = self.get_compiled_fun(&mut fun_val);

                if ($argc as usize) != entry.num_params {
                    // Reporting the error walks the frames, which locks
                    // the VM again, so what it needs is copied out and the
                    // lock released first
                    let (fun_name, fun_pos) = {
                        let vm = self.vm.lock().unwrap();
                        let fun = &vm.prog.funs[&fun_id];
                        (fun.name.clone(), fun.pos)
                    };

                    error!(
                        "incorrect argument count in call to function \"{}\", defined at {}, received {} arguments, expected {}",
                        fun_name,
                        fun_pos,
                        $argc,
                        entry.num_params
                    );
                }

                (fun_val, fun_id, entry)
            }}
        }

        'exec: loop
        {
            // Every compiled function ends with a return instruction, so
            // execution can never run past the end of the insn stream.
            // That makes the load in bounds and keeps the increment below
            // the length, so neither needs to be checked here.
            debug_assert!(pc < self.insns.len());
            let insn = unsafe { *self.insns.get_unchecked(pc) };
            let this_pc = pc;
            pc = unsafe { pc.unchecked_add(1) };

            // Handle a runtime error out of line so `format!`, frame
            // unwinding, and `String` drop glue stay out of `Actor::call`.
            macro_rules! error {
                ($insn_name: literal, $msg: literal) => {{
                    let (new_bp, new_pc) = self.unwind_error($insn_name, $msg, this_pc, bp);
                    bp = new_bp;
                    pc = new_pc;
                    continue 'exec;
                }};

                ($insn_name: literal, $format_str: literal, $($arg: expr),+ $(,)?) => {{
                    let (new_bp, new_pc) = self.unwind_error_with(
                        $insn_name,
                        this_pc,
                        bp,
                        move || format!($format_str, $($arg),+),
                    );
                    bp = new_bp;
                    pc = new_pc;
                    continue 'exec;
                }};

                ($msg: literal) => {
                    error!("", $msg)
                };

                ($format_str: literal, $($arg: expr),+ $(,)?) => {
                    error!("", $format_str, $($arg),+)
                };
            }

            // Report an index that fell outside the array or bytearray it
            // was applied to, out of line.
            macro_rules! index_error {
                ($insn_name: literal, $type_name: literal, $idx: expr, $len: expr) => {{
                    let (new_bp, new_pc) = self.unwind_index_error(
                        $insn_name,
                        $type_name,
                        $idx,
                        $len,
                        this_pc,
                        bp,
                    );
                    bp = new_bp;
                    pc = new_pc;
                    continue 'exec;
                }};
            }

            match insn.opcode() {
                Opcode::nop => {},

                Opcode::breakpoint => {},

                // The position is reported from the instruction position
                // map, like it is for any other instruction
                Opcode::panic => {
                    error!("explicit panic");
                }

                Opcode::load_imm40 => {
                    let opnds = insns::load_imm40::decode(insn);
                    set_reg!(opnds.dst, Value::from_raw_bits(opnds.imm as u64));
                }

                Opcode::load_const => {
                    let opnds = insns::load_const::decode(insn);
                    let val = self.consts[opnds.slot as usize];
                    set_reg!(opnds.dst, val);
                }

                Opcode::mov => {
                    let opnds = insns::mov::decode(insn);
                    set_reg!(opnds.dst, get_reg!(opnds.src));
                }

                Opcode::get_global => {
                    let opnds = insns::get_global::decode(insn);
                    let idx = opnds.idx as usize;

                    if idx >= self.globals.len() {
                        error!("get_global", "invalid global index {}", idx);
                    }

                    let val = self.globals[idx];

                    if val.is_undef() {
                        error!("get_global", "attempting to read uninitialized global");
                    }

                    set_reg!(opnds.dst, val);
                }

                Opcode::set_global => {
                    let opnds = insns::set_global::decode(insn);
                    let idx = opnds.idx as usize;

                    if idx >= self.globals.len() {
                        error!("set_global", "invalid global index {}", idx);
                    }

                    self.globals[idx] = get_reg!(opnds.src);
                }

                Opcode::add => arith_insn!(insn, "add", add, checked_add, raw_bits, f64::add, add_slow),
                Opcode::sub => arith_insn!(insn, "sub", sub, checked_sub, raw_bits, f64::sub, sub_slow),
                Opcode::mul => arith_insn!(insn, "mul", mul, checked_mul, as_fixnum, f64::mul, mul_slow),

                Opcode::add_imm16 => arith_imm_insn!(insn, "add", add_imm16, checked_add, raw_bits, add_slow),
                Opcode::sub_imm16 => arith_imm_insn!(insn, "sub", sub_imm16, checked_sub, raw_bits, sub_slow),
                Opcode::mul_imm16 => arith_imm_insn!(insn, "mul", mul_imm16, checked_mul, as_fixnum, mul_slow),

                // Division always produces a float
                // Division by zero produces an infinity (this is intentional)
                Opcode::div => {
                    let opnds = insns::div::decode(insn);
                    let v0 = get_reg!(opnds.a);
                    let v1 = get_reg!(opnds.b);

                    if v0.is_flonum() && v1.is_flonum() {
                        if let Some(r) = Value::try_flonum(v0.as_flonum() / v1.as_flonum()) {
                            set_reg!(opnds.dst, r);
                            continue;
                        }
                    }

                    let r = unwrap_result!("div", self.div_num(v0, v1));
                    set_reg!(opnds.dst, r);
                }

                // Division by zero will cause a panic (this is intentional)
                Opcode::modulo => {
                    let opnds = insns::modulo::decode(insn);
                    let v0 = get_reg!(opnds.a);
                    let v1 = get_reg!(opnds.b);

                    // A remainder is smaller than its divisor, so it
                    // always fits back into a fixnum
                    if v0.is_fixnum() && v1.is_fixnum() {
                        if let Some(rem) = v0.as_fixnum().checked_rem(v1.as_fixnum()) {
                            set_reg!(opnds.dst, Value::fixnum(rem));
                            continue;
                        }
                    }

                    if v0.is_flonum() && v1.is_flonum() {
                        if let Some(r) = Value::try_flonum(v0.as_flonum() % v1.as_flonum()) {
                            set_reg!(opnds.dst, r);
                            continue;
                        }
                    }

                    let r = unwrap_result!("modulo", self.modulo_slow(v0, v1));
                    set_reg!(opnds.dst, r);
                }

                Opcode::bit_or => bitop_insn!(insn, "bit_or", bit_or, |, bit_or_slow),
                Opcode::bit_and => bitop_insn!(insn, "bit_and", bit_and, &, bit_and_slow),
                Opcode::bit_xor => bitop_insn!(insn, "bit_xor", bit_xor, ^, bit_xor_slow),

                Opcode::bit_and_mask => {
                    let opnds = insns::bit_and_mask::decode(insn);
                    let v0 = get_reg!(opnds.a);
                    let mask = ((1i64 << opnds.len) - 1) << opnds.lo;

                    // A fixnum's tag is zero, so masking the tagged word
                    // leaves a correctly tagged result
                    if v0.is_fixnum() {
                        let tagged = Value::fixnum(mask).raw_bits();
                        set_reg!(opnds.dst, Value::from_raw_bits(v0.raw_bits() & tagged));
                        continue;
                    }

                    let r = unwrap_result!("bit_and", self.bit_and_slow(v0, Value::fixnum(mask)));
                    set_reg!(opnds.dst, r);
                }

                Opcode::rshift_mask => {
                    let opnds = insns::rshift_mask::decode(insn);
                    let v0 = get_reg!(opnds.a);
                    let mask = ((1i64 << opnds.len) - 1) << opnds.lo;

                    // Shifting a fixnum right keeps it in range, and its
                    // tag is zero, so both steps stay on the tagged word
                    if v0.is_fixnum() {
                        let shifted = Value::fixnum(v0.as_fixnum() >> opnds.shift);
                        let tagged = Value::fixnum(mask).raw_bits();
                        set_reg!(opnds.dst, Value::from_raw_bits(shifted.raw_bits() & tagged));
                        continue;
                    }

                    let amount = Value::fixnum(opnds.shift as i64);
                    let shifted = unwrap_result!("rshift", self.rshift_slow(v0, amount));
                    let r = unwrap_result!("bit_and", self.bit_and_slow(shifted, Value::fixnum(mask)));
                    set_reg!(opnds.dst, r);
                }

                Opcode::bit_not => {
                    let opnds = insns::bit_not::decode(insn);
                    let v0 = get_reg!(opnds.src);

                    match v0.to_i64() {
                        Some(v) => { let r = self.int64(!v); set_reg!(opnds.dst, r); }
                        None => error!("bit_not", "unsupported type in bitwise not {:?}", v0)
                    }
                }

                // Integer left shift
                Opcode::lshift => {
                    let opnds = insns::lshift::decode(insn);
                    let v0 = get_reg!(opnds.a);
                    let v1 = get_reg!(opnds.b);

                    // The shift can push bits out of fixnum range, so the
                    // result has to be checked rather than retagged
                    if v0.is_fixnum() && v1.is_fixnum() {
                        let shift = v1.as_fixnum();

                        if shift >= 0 && shift < 62 {
                            if let Some(r) = Value::try_fixnum(v0.as_fixnum() << shift) {
                                set_reg!(opnds.dst, r);
                                continue;
                            }
                        }
                    }

                    let r = unwrap_result!("lshift", self.lshift_slow(v0, v1));
                    set_reg!(opnds.dst, r);
                }

                // Integer right shift
                Opcode::rshift => {
                    let opnds = insns::rshift::decode(insn);
                    let v0 = get_reg!(opnds.a);
                    let v1 = get_reg!(opnds.b);

                    // Shifting a fixnum right keeps it in range, so only
                    // the bits the tag occupies have to be cleared
                    if v0.is_fixnum() && v1.is_fixnum() {
                        let shift = v1.as_fixnum();

                        if shift >= 0 && shift < 62 {
                            set_reg!(opnds.dst, Value::fixnum(v0.as_fixnum() >> shift));
                            continue;
                        }
                    }

                    let r = unwrap_result!("rshift", self.rshift_slow(v0, v1));
                    set_reg!(opnds.dst, r);
                }

                // Shift by a constant. The amount is below the word size
                // by construction, so only the operand has to be checked
                Opcode::lshift_imm => {
                    let opnds = insns::lshift_imm::decode(insn);
                    let v0 = get_reg!(opnds.a);

                    if v0.is_fixnum() {
                        if let Some(r) = Value::try_fixnum(v0.as_fixnum() << opnds.shift) {
                            set_reg!(opnds.dst, r);
                            continue;
                        }
                    }

                    let amount = Value::fixnum(opnds.shift as i64);
                    let r = unwrap_result!("lshift", self.lshift_slow(v0, amount));
                    set_reg!(opnds.dst, r);
                }

                Opcode::rshift_imm => {
                    let opnds = insns::rshift_imm::decode(insn);
                    let v0 = get_reg!(opnds.a);

                    // Shifting a fixnum right keeps it in range, so only
                    // the bits the tag occupies have to be cleared
                    if v0.is_fixnum() {
                        set_reg!(opnds.dst, Value::fixnum(v0.as_fixnum() >> opnds.shift));
                        continue;
                    }

                    let amount = Value::fixnum(opnds.shift as i64);
                    let r = unwrap_result!("rshift", self.rshift_slow(v0, amount));
                    set_reg!(opnds.dst, r);
                }

                // Logical negation
                Opcode::not => {
                    let opnds = insns::not::decode(insn);
                    let v0 = get_reg!(opnds.src);

                    match v0.to_bool() {
                        Some(b) => set_reg_bool!(opnds.dst, !b),
                        None => error!("not", "unsupported type in logical not {:?}", v0)
                    }
                }

                // Create a new closure
                Opcode::clos_new => {
                    let opnds = insns::clos_new::decode(insn);
                    let num_slots = opnds.num_slots as usize;

                    self.gc_check(Closure::alloc_size(num_slots), &mut []);

                    let fun_id = FunId::from(opnds.fun_id as usize);
                    let clos = Closure::new(fun_id, num_slots, &mut self.alloc);
                    set_reg!(opnds.dst, clos);
                }

                // Set a closure slot
                Opcode::clos_set => {
                    let opnds = insns::clos_set::decode(insn);
                    let clos = get_reg!(opnds.clos);
                    let val = get_reg!(opnds.src);

                    match clos.to_clos() {
                        Some(clos) => clos.set(opnds.idx as usize, val),
                        None => error!("clos_set", "expected closure")
                    }
                }

                // Get a closure slot for the function currently executing
                Opcode::clos_get => {
                    let opnds = insns::clos_get::decode(insn);
                    let fun = self.frames[self.frames.len() - 1].fun;

                    let val = match fun.to_clos() {
                        Some(clos) => clos.get(opnds.idx as usize),
                        None => error!("clos_get", "not a closure")
                    };

                    if val.is_undef() {
                        error!("clos_get", "executing uninitialized closure");
                    }

                    set_reg!(opnds.dst, val);
                }

                // Create a new mutable cell
                Opcode::cell_new => {
                    let opnds = insns::cell_new::decode(insn);

                    self.gc_check(HEADER_SIZE + size_of::<Value>(), &mut []);

                    let p_cell = self.alloc.alloc_boxed(Value::NIL, Tag::Cell);
                    set_reg!(opnds.dst, Value::cell(p_cell));
                }

                // Set the value stored in a mutable cell
                Opcode::cell_set => {
                    let opnds = insns::cell_set::decode(insn);
                    let cell = get_reg!(opnds.cell);
                    let val = get_reg!(opnds.src);

                    match cell.to_cell() {
                        Some(p_cell) => *p_cell = val,
                        None => error!("cell_set", "expected cell")
                    };
                }

                // Get the value stored in a mutable cell
                Opcode::cell_get => {
                    let opnds = insns::cell_get::decode(insn);
                    let cell = get_reg!(opnds.cell);

                    let val = match cell.to_cell() {
                        Some(p_cell) => *p_cell,
                        None => error!("cell_get", "invalid cell in cell_get")
                    };

                    set_reg!(opnds.dst, val);
                }

                Opcode::instanceof => {
                    let opnds = insns::instanceof::decode(insn);
                    let val = get_reg!(opnds.val);
                    let class_id = ClassId::from(opnds.class_id as usize);
                    set_reg_bool!(opnds.dst, crate::libcore::get_class_id(val) == class_id);
                }

                Opcode::instanceof_sub => {
                    let opnds = insns::instanceof_sub::decode(insn);
                    let val = get_reg!(opnds.val);
                    let class_id = ClassId::from(opnds.class_id as usize);
                    // Only user objects can have an ancestor chain
                    let result = match val.type_of() {
                        Type::Object => self.is_subclass(val.as_obj().class_id(), class_id),
                        _ => false,
                    };
                    set_reg_bool!(opnds.dst, result);
                }

                // Create new empty dictionary
                Opcode::dict_new => {
                    let opnds = insns::dict_new::decode(insn);
                    self.gc_check(Dict::alloc_size(0), &mut []);
                    let dict = Dict::with_capacity(0, &mut self.alloc);
                    set_reg!(opnds.dst, dict);
                }

                // Create new empty array
                Opcode::arr_new => {
                    let opnds = insns::arr_new::decode(insn);
                    let capacity = opnds.capacity as usize;

                    self.gc_check(Array::alloc_size(capacity), &mut []);
                    let arr = Array::with_capacity(capacity, &mut self.alloc);
                    set_reg!(opnds.dst, arr);
                }

                // Append an element at the end of an array
                // This instruction is used to construct array literals
                Opcode::arr_push => {
                    let opnds = insns::arr_push::decode(insn);
                    let arr = get_reg!(opnds.arr);
                    let val = get_reg!(opnds.val);
                    crate::array::array_push(self, arr, val).unwrap();
                }

                // Clone a bytearray
                Opcode::ba_clone => {
                    let opnds = insns::ba_clone::decode(insn);
                    let mut val = get_reg!(opnds.src);
                    let ba = unwrap_ba!(val, "ba_clone");

                    self.gc_check(ByteArray::alloc_size(ba.num_bytes()), &mut [&mut val]);

                    let ba_clone = val.as_ba().clone(&mut self.alloc);
                    set_reg!(opnds.dst, ba_clone);
                }

                // Get object field
                Opcode::get_field => {
                    let opnds = insns::get_field::decode(insn);
                    let obj = get_reg!(opnds.obj);
                    let cache = &self.prop_caches[opnds.cache as usize];
                    let (key, slot_idx) = (cache.key, cache.slot_idx);

                    // Fast path: an object of the class this site last
                    // resolved. One header load and one compare settle
                    // both, and everything else goes out of line, so that
                    // the interpreter loop carries only this
                    if obj.is_heap() && obj.guard_key() == key {
                        let val = obj.as_obj().get(slot_idx as usize);

                        if !val.is_undef() {
                            set_reg!(opnds.dst, val);
                            continue;
                        }
                    }

                    let val = unwrap_result!("get_field", self.get_field_slow(obj, opnds.cache));
                    set_reg!(opnds.dst, val);
                }

                // Set object field
                Opcode::set_field => {
                    let opnds = insns::set_field::decode(insn);
                    let obj = get_reg!(opnds.obj);
                    let val = get_reg!(opnds.src);
                    let cache = &self.prop_caches[opnds.cache as usize];
                    let (key, slot_idx) = (cache.key, cache.slot_idx);

                    if obj.is_heap() && obj.guard_key() == key {
                        obj.as_obj().set(slot_idx as usize, val);
                        continue;
                    }

                    unwrap_result!("set_field", self.set_field_slow(obj, val, opnds.cache));
                }

                Opcode::get_index => {
                    let opnds = insns::get_index::decode(insn);
                    let arr = get_reg!(opnds.arr);
                    let idx = get_reg!(opnds.idx);

                    if !arr.is_heap() {
                        error!("get_index", "expected array or dict type in get_index");
                    }

                    // Each arm tests its own index, so nothing about how the
                    // lookup went has to be carried out of the match
                    let val = match arr.heap_tag() {
                        Tag::Array => {
                            let elem_idx = unwrap_usize!(idx, "get_index");
                            let arr = arr.as_arr();
                            let val = arr.get(elem_idx);

                            if val.is_undef() {
                                index_error!("get_index", "array", idx, arr.len());
                            }

                            val
                        }

                        Tag::ByteArray => {
                            let byte_idx = unwrap_usize!(idx, "get_index");
                            let ba = arr.as_ba();

                            match ba.get::<u8>(byte_idx) {
                                Some(b) => Value::from(b),
                                None => index_error!("get_index", "ByteArray", idx, ba.num_bytes())
                            }
                        }

                        Tag::Dict => {
                            if !Dict::is_valid_key(idx) {
                                error!("get_index", "{}", Dict::invalid_key_msg(idx));
                            }

                            match arr.as_dict().get(idx) {
                                Some(v) => v,
                                None => error!("get_index", "key {} not found in dict", Dict::key_repr(idx))
                            }
                        }

                        _ => error!("get_index", "expected array or dict type in get_index")
                    };

                    set_reg!(opnds.dst, val);
                }

                Opcode::set_index => {
                    let opnds = insns::set_index::decode(insn);
                    let mut arr = get_reg!(opnds.arr);
                    let mut idx = get_reg!(opnds.idx);
                    let mut val = get_reg!(opnds.src);

                    if !arr.is_heap() {
                        error!("set_index", "expected array or dict type");
                    }

                    // As in get_index, each arm tests its own index rather
                    // than reporting back to a shared test after the match
                    match arr.heap_tag() {
                        Tag::Array => {
                            let elem_idx = unwrap_usize!(idx, "set_index");
                            let arr = arr.as_arr();

                            if !arr.set(elem_idx, val) {
                                index_error!("set_index", "array", idx, arr.len());
                            }
                        }

                        Tag::ByteArray => {
                            let byte_idx = unwrap_usize!(idx, "set_index");
                            let b = unwrap_u8!(val, "set_index");
                            let ba = arr.as_ba();

                            if !ba.set::<u8>(byte_idx, b) {
                                index_error!("set_index", "ByteArray", idx, ba.num_bytes());
                            }
                        }

                        Tag::Dict => {
                            if !Dict::is_valid_key(idx) {
                                error!("set_index", "{}", Dict::invalid_key_msg(idx));
                            }

                            let alloc_size = arr.as_dict().will_allocate();
                            self.gc_check(
                                alloc_size,
                                &mut [&mut arr, &mut idx, &mut val],
                            );

                            arr.as_dict().set(idx, val, &mut self.alloc);
                        }

                        _ => error!("set_index", "expected array or dict type")
                    }
                }

                // Jump if true
                Opcode::if_true => {
                    let opnds = insns::if_true::decode(insn);
                    let v = get_reg!(opnds.val);

                    if v.is_true() {
                        pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                    } else if !v.is_false() {
                        error!("if_true", "if_true instruction only accepts boolean values");
                    }
                }

                // Jump if false
                Opcode::if_false => {
                    let opnds = insns::if_false::decode(insn);
                    let v = get_reg!(opnds.val);

                    if v.is_false() {
                        pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                    } else if !v.is_true() {
                        error!("if_false", "if_false instruction only accepts boolean values");
                    }
                }

                Opcode::jlt => cmp_branch!(insn, "lt", jlt, <, cmp_lt, false),
                Opcode::jle => cmp_branch!(insn, "le", jle, <=, cmp_le, false),
                Opcode::jgt => cmp_branch!(insn, "gt", jgt, >, cmp_gt, false),
                Opcode::jge => cmp_branch!(insn, "ge", jge, >=, cmp_ge, false),

                Opcode::jnlt => cmp_branch!(insn, "lt", jnlt, <, cmp_lt, true),
                Opcode::jnle => cmp_branch!(insn, "le", jnle, <=, cmp_le, true),
                Opcode::jngt => cmp_branch!(insn, "gt", jngt, >, cmp_gt, true),
                Opcode::jnge => cmp_branch!(insn, "ge", jnge, >=, cmp_ge, true),

                Opcode::jeq => {
                    let opnds = insns::jeq::decode(insn);

                    if get_reg!(opnds.a) == get_reg!(opnds.b) {
                        pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                    }
                }

                Opcode::jne => {
                    let opnds = insns::jne::decode(insn);

                    if get_reg!(opnds.a) != get_reg!(opnds.b) {
                        pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                    }
                }

                Opcode::jlt_imm16 => cmp_branch_imm!(insn, "lt", jlt_imm16, <, cmp_lt, false),
                Opcode::jle_imm16 => cmp_branch_imm!(insn, "le", jle_imm16, <=, cmp_le, false),
                Opcode::jgt_imm16 => cmp_branch_imm!(insn, "gt", jgt_imm16, >, cmp_gt, false),
                Opcode::jge_imm16 => cmp_branch_imm!(insn, "ge", jge_imm16, >=, cmp_ge, false),

                Opcode::jnlt_imm16 => cmp_branch_imm!(insn, "lt", jnlt_imm16, <, cmp_lt, true),
                Opcode::jnle_imm16 => cmp_branch_imm!(insn, "le", jnle_imm16, <=, cmp_le, true),
                Opcode::jngt_imm16 => cmp_branch_imm!(insn, "gt", jngt_imm16, >, cmp_gt, true),
                Opcode::jnge_imm16 => cmp_branch_imm!(insn, "ge", jnge_imm16, >=, cmp_ge, true),

                Opcode::jeq_imm16 => {
                    let opnds = insns::jeq_imm16::decode(insn);

                    if get_reg!(opnds.a) == Value::fixnum(opnds.imm as i64) {
                        pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                    }
                }

                Opcode::jne_imm16 => {
                    let opnds = insns::jne_imm16::decode(insn);

                    if get_reg!(opnds.a) != Value::fixnum(opnds.imm as i64) {
                        pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                    }
                }

                // Unconditional jump
                Opcode::jmp => {
                    let opnds = insns::jmp::decode(insn);
                    pc = ((pc as i64) + (opnds.disp as i64)) as usize;
                }

                // Call a host function the VM provides
                Opcode::call_host => {
                    let opnds = insns::call_host::decode(insn);
                    let host_fn = HostFnId::from_index(opnds.host_fn).get();
                    let base_reg = bp + opnds.start_reg as usize;

                    // The callee is named in the instruction, so the arity
                    // was settled when the program was compiled
                    unwrap_result!("", self.call_host_unchecked(host_fn, base_reg, opnds.argc as usize));
                }

                // Call a function by id. The callee is statically known,
                // so this resolves once and becomes a call_pc
                Opcode::call_direct => {
                    let opnds = insns::call_direct::decode(insn);
                    let fun_id = FunId::from(opnds.fun as usize);
                    let (fun_val, _, entry) = resolve_callee!(Value::fun(fun_id), opnds.argc);

                    // The callee cannot change, so the site is rewritten
                    // rather than guarded
                    let cache = self.new_call_cache_entry(CallCache {
                        fun_id,
                        entry_pc: entry.entry_pc as u32,
                        frame_size: entry.frame_size as u16,
                        ..CallCache::default()
                    });
                    self.insns[this_pc] = Insn::call_pc(opnds.start_reg, opnds.argc, cache);

                    push_frame!(fun_val, opnds.start_reg, entry.entry_pc, entry.frame_size);
                }

                // Call a function whose entry point is already known
                Opcode::call_pc => {
                    let opnds = insns::call_pc::decode(insn);
                    let cache = &self.call_caches[opnds.cache as usize];
                    let (fun_id, entry_pc, frame_size) =
                        (cache.fun_id, cache.entry_pc, cache.frame_size);

                    push_frame!(Value::fun(fun_id), opnds.start_reg, entry_pc, frame_size);
                }

                // Call a function value. The callee sits just past the
                // arguments, where this frame will overwrite it
                Opcode::call_opnd => {
                    let opnds = insns::call_opnd::decode(insn);
                    let fun_val = get_reg!(opnds.start_reg as usize + opnds.argc as usize);

                    // A closure and the function it closes over share an
                    // entry point, so the guard is on the function id and
                    // the frame records the closure itself
                    if let Some(fun_id) = fun_val.to_fun_id() {
                        let cache = &self.call_caches[opnds.cache as usize];

                        if cache.fun_id == fun_id {
                            let (entry_pc, frame_size) = (cache.entry_pc, cache.frame_size);
                            push_frame!(fun_val, opnds.start_reg, entry_pc, frame_size);
                            continue;
                        }
                    } else if let Some(f) = fun_val.to_host_fn() {
                        let base_reg = bp + opnds.start_reg as usize;

                        unwrap_result!("", self.call_host(f, base_reg, opnds.argc as usize));

                        continue;
                    }

                    let (fun_val, fun_id, entry) = resolve_callee!(fun_val, opnds.argc);

                    let cache = &mut self.call_caches[opnds.cache as usize];
                    cache.fun_id = fun_id;
                    cache.entry_pc = entry.entry_pc as u32;
                    cache.frame_size = entry.frame_size as u16;

                    push_frame!(fun_val, opnds.start_reg, entry.entry_pc, entry.frame_size);
                }

                // Call a method on the value in start_reg
                Opcode::call_method => {
                    let opnds = insns::call_method::decode(insn);
                    let self_val = get_reg!(opnds.start_reg);

                    let cache = &self.call_caches[opnds.cache as usize];
                    let (name, key) = (cache.name, cache.key);

                    // Guard that self is an object of the class this site
                    // last looked the method up on
                    if self_val.is_heap() && self_val.guard_key() == key {
                        let cache = &self.call_caches[opnds.cache as usize];
                        let (fun_id, entry_pc, frame_size) =
                            (cache.fun_id, cache.entry_pc, cache.frame_size);
                        push_frame!(Value::fun(fun_id), opnds.start_reg, entry_pc, frame_size);
                        continue;
                    }

                    match self_val.to_obj() {
                        Some(obj) => {
                            // Read before the call below, which can compile
                            // the callee and collect, leaving obj behind
                            let class_id = obj.class_id();

                            let fun_id = match self.get_method_of(class_id, name) {
                                None => {
                                    let method = self.name_str(name).to_string();
                                    let class = self.get_class_name(class_id);
                                    error!("call to method `{}`, not found on class `{}`", method, class)
                                }
                                Some(fun_id) => fun_id,
                            };

                            let (fun_val, _, entry) = resolve_callee!(Value::fun(fun_id), opnds.argc);

                            let cache = &mut self.call_caches[opnds.cache as usize];
                            cache.key = Header::object_key(usize::from(class_id));
                            cache.fun_id = fun_id;
                            cache.entry_pc = entry.entry_pc as u32;
                            cache.frame_size = entry.frame_size as u16;

                            push_frame!(fun_val, opnds.start_reg, entry.entry_pc, entry.frame_size);
                        }

                        // Call to a primitive e.g. Int64/Float64/immediate (not an object)
                        None => {
                            let host_fn = match crate::libcore::get_method(self_val, self.name_str(name)) {
                                None => {
                                    let method = self.name_str(name).to_string();
                                    error!("call to unknown method `{}`", method)
                                }
                                Some(id) => id,
                            };

                            // Patch this instruction to avoid the method
                            // lookup next time. Bools and classes are left
                            // alone because their methods depend on more
                            // than the receiver's kind.
                            if host_fn == HostFnId::int64_idiv {
                                // Integer division is common enough in hot
                                // loops to be worth its own instruction
                                self.insns[this_pc] = Insn::call_idiv_int(
                                    opnds.start_reg,
                                    opnds.argc,
                                    opnds.cache,
                                );
                            }
                            else if let Some(guard) = self_val.host_guard() {
                                self.call_caches[opnds.cache as usize].host_fn = host_fn;
                                self.insns[this_pc] = Insn::call_method_host(
                                    opnds.start_reg,
                                    opnds.argc,
                                    guard,
                                    opnds.cache,
                                );
                            }

                            let base_reg = bp + opnds.start_reg as usize;

                            unwrap_result!("", self.call_host(host_fn.get(), base_reg, opnds.argc as usize));
                        }
                    }
                }

                // Integer division, specialized from a call_method site.
                // Saves the whole host-call sequence: no cache load, no
                // arity dispatch, no unwrapping and re-boxing of Values
                Opcode::call_idiv_int => {
                    let opnds = insns::call_idiv_int::decode(insn);
                    let v0 = get_reg!(opnds.start_reg);
                    let v1 = get_reg!(opnds.start_reg as usize + 1);

                    if v0.is_fixnum() && v1.is_fixnum() {
                        if let Some(q) = v0.as_fixnum().checked_div(v1.as_fixnum()) {
                            if let Some(r) = Value::try_fixnum(q) {
                                set_reg!(opnds.start_reg, r);
                                continue;
                            }
                        }
                    }

                    // An integer receiver that missed the fast path: a boxed
                    // int64, a division by zero, or the one quotient that
                    // overflows. The method itself settles those, and it is
                    // a plain Rust call, not a dispatch
                    if v0.type_of() == Type::Int64 {
                        let res = crate::libcore::int64_idiv(self, v0, v1);

                        if res.is_err() {
                            error!("error during call to host function `idiv`:\n{}", res.take_msg());
                        }

                        set_reg!(opnds.start_reg, res.value());
                        continue;
                    }

                    // Not an integer at all, so this site has to go back to a
                    // real method call. Both forms take the same operands, so
                    // deoptimizing is a write of the opcode
                    self.insns[this_pc] = Insn::call_method(
                        opnds.start_reg,
                        opnds.argc,
                        opnds.cache,
                    );
                    pc = this_pc;
                }

                // Call a host method, guarded on the receiver's type tag
                Opcode::call_method_host => {
                    let opnds = insns::call_method_host::decode(insn);
                    let self_val = get_reg!(opnds.start_reg);

                    // Guard that self still has the type the method was found on
                    if self_val.matches_host_guard(opnds.guard) {
                        let host_fn = self.call_caches[opnds.cache as usize].host_fn.get();
                        let base_reg = bp + opnds.start_reg as usize;

                        // This site only became `call_method_host` after a
                        // call the unspecialized form checked the arity of
                        unwrap_result!("", self.call_host_unchecked(host_fn, base_reg, opnds.argc as usize));

                        continue;
                    }

                    // The guard failed. Both forms take the same operands,
                    // so deoptimizing is a write of the opcode
                    self.insns[this_pc] = Insn::call_method(
                        opnds.start_reg,
                        opnds.argc,
                        opnds.cache,
                    );
                    pc = this_pc;
                }

                // Allocate a class instance and run its constructor
                Opcode::new => {
                    let opnds = insns::new::decode(insn);
                    let class_id = ClassId::from(opnds.class_id as usize);
                    let num_slots = self.get_num_slots(class_id);

                    self.gc_check(Object::alloc_size(num_slots), &mut []);

                    // The object is the constructor's self argument, and
                    // also what the call leaves behind as its result
                    let obj_val = Object::new(class_id, num_slots, &mut self.alloc);
                    set_reg!(opnds.start_reg, obj_val);

                    let init_fun = self.get_method(class_id, "init");

                    if let Some(fun_id) = init_fun {
                        let (fun_val, _, entry) = resolve_callee!(Value::fun(fun_id), opnds.argc);

                        // The class is statically known, so the site is
                        // rewritten rather than guarded
                        let cache = self.new_call_cache_entry(CallCache {
                            key: Header::object_key(usize::from(class_id)),
                            fun_id,
                            entry_pc: entry.entry_pc as u32,
                            frame_size: entry.frame_size as u16,
                            num_slots: num_slots as u16,
                            ..CallCache::default()
                        });
                        self.insns[this_pc] = Insn::new_known_ctor(opnds.start_reg, opnds.argc, cache);

                        push_frame!(fun_val, opnds.start_reg, entry.entry_pc, entry.frame_size);
                    } else {
                        // Symbol resolution rejects this, so it should not happen
                        let class_name = self.get_class_name(class_id);
                        error!(
                            "class `{}` has no init method and cannot be instantiated",
                            class_name,
                        );
                    }
                }

                // Allocate a class instance whose constructor is known
                Opcode::new_known_ctor => {
                    let opnds = insns::new_known_ctor::decode(insn);
                    let cache = &self.call_caches[opnds.cache as usize];
                    let num_slots = cache.num_slots as usize;
                    let class_id = ClassId::from(Header::class_id_of_key(cache.key));
                    let (fun_id, entry_pc, frame_size) =
                        (cache.fun_id, cache.entry_pc, cache.frame_size);

                    self.gc_check(Object::alloc_size(num_slots), &mut []);

                    let obj_val = Object::new(class_id, num_slots, &mut self.alloc);
                    set_reg!(opnds.start_reg, obj_val);

                    push_frame!(Value::fun(fun_id), opnds.start_reg, entry_pc, frame_size);
                }

                Opcode::ret => {
                    let opnds = insns::ret::decode(insn);
                    let ret_val = get_reg!(opnds.src);
                    do_return!(ret_val);
                }

                Opcode::ret_imm40 => {
                    let opnds = insns::ret_imm40::decode(insn);
                    do_return!(Value::from_raw_bits(opnds.imm as u64));
                }

                Opcode::throw => {
                    let opnds = insns::throw::decode(insn);
                    let thrown_val = get_reg!(opnds.src);

                    // Two-phase unwind: search frames first so an uncaught
                    // exception still reports the full backtrace
                    match self.find_catch_handler(this_pc) {
                        Some((target_idx, handler)) => {
                            while self.frames.len() - 1 > target_idx {
                                let frame = self.frames.pop().unwrap();
                                self.stack.resize(frame.prev_top, Value::FIXNUM_ZERO);
                                bp = frame.prev_bp;
                            }

                            if let Some(reg) = handler.catch_reg {
                                set_reg!(reg, thrown_val);
                            }

                            pc = handler.handler_pc;
                        }

                        None => {
                            self.report_uncaught_exception(thrown_val, this_pc);
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone)]
struct ActorTx
{
    sender: mpsc::SyncSender<Message>,
    msg_alloc: Weak<Mutex<Alloc>>,
}

pub struct VM
{
    // Program to run
    prog: Program,

    // Next actor id to assign
    next_actor_id: u64,

    // Map from actor ids to (parent_id, thread join handle)
    threads: HashMap<u64, (u64, thread::JoinHandle<Value>)>,

    // Map from actor ids to message queue endpoints
    actor_txs: HashMap<u64, ActorTx>,

    // Reference to self
    // Needed to instantiate actors
    vm: Option<Arc<Mutex<VM>>>,
}

// Needed to send Arc<Mutex<VM>> to thread
unsafe impl Send for VM {}

// Note: all VM methods operate on an Arc<Mutex<VM>>
// This is because we want to avoid people grabbing
// the lock for the entire duration of a call.
impl VM
{
    pub fn new(prog: Program) -> Arc<Mutex<VM>>
    {
        let vm = Self {
            prog,
            next_actor_id: 0,
            threads: HashMap::default(),
            actor_txs: HashMap::default(),
            vm: None
        };

        let vm = Arc::new(Mutex::new(vm));

        // Store a reference to the mutex on the VM
        // This is so we can pass this reference to threads
        vm.lock().unwrap().vm = Some(vm.clone());

        vm
    }

    // Create a new actor
    pub fn new_actor(parent: &mut Actor, fun: Value, args: Vec<Value>) -> u64
    {
        // Assign an actor id
        let mut vm_ref = parent.vm.lock().unwrap();
        let actor_id = vm_ref.next_actor_id;
        let parent_id = parent.actor_id;
        vm_ref.next_actor_id += 1;
        drop(vm_ref);

        // Create a message queue for the actor
        let (queue_tx, queue_rx) = mpsc::sync_channel::<Message>(1024);

        // Create an allocator to send messages to the actor
        let msg_alloc = Alloc::for_messages();

        // Build the new actor's heap here and copy its function and
        // globals directly into it. Routing them through the message
        // allocator instead would cap them at its fixed size, and would
        // leave the actor referencing memory outside its own heap.
        // What we copy over cannot come out larger than the parent's
        // heap, and the new heap is sized from the live data below, so
        // this covers both
        let mut alloc = Alloc::new();
        let heap_bytes = std::cmp::max(
            (parent.alloc.bytes_used() * 3) / 2,
            INIT_SIZE,
        );
        alloc.grow_reserve(heap_bytes);
        alloc.grow(heap_bytes);

        // Copy the function/closure and the parent's globals. This reads
        // out of the parent's live heap, so the forwarding addresses left
        // behind have to be taken back out afterwards.
        let mut globals = parent.globals.clone();
        let mut str_table = std::mem::take(&mut parent.str_table);
        let mut undo_log = std::mem::take(&mut parent.undo_log);

        let mut copier = Copier::with_undo(
            &mut alloc,
            &mut str_table,
            &mut undo_log
        );
        let fun = copier.forward(fun);
        for val in &mut globals {
            *val = copier.forward(*val);
        }
        copier.run();

        undo_forwarding(&mut undo_log);
        parent.str_table = str_table;
        parent.undo_log = undo_log;

        // Give the new heap room to run, but not the whole upper bound
        let live_bytes = alloc.bytes_used();
        alloc.shrink_to(std::cmp::max((live_bytes * 3) / 2, INIT_SIZE));

        // Wrap the message allocator in a shared mutex
        let msg_alloc = Arc::new(Mutex::new(msg_alloc));

        // Info needed to send the actor a message
        let actor_tx = ActorTx {
            sender: queue_tx,
            msg_alloc: Arc::downgrade(&msg_alloc),
        };

        // Spawn a new thread for the actor
        let vm_mutex = parent.vm.clone();
        let handle = thread::spawn(move || {
            let mut actor = Actor::new(
                actor_id,
                Some(parent_id),
                vm_mutex,
                alloc,
                msg_alloc,
                queue_rx,
                globals,
            );

            let ret_val = actor.call(fun, &args);

            // TODO: a possible solution here would be to copy heap return
            // values into our own message allocator, which will continue to
            // live and won't be garbage collected since this actor is done
            // executing

            // Deny returning a heap-allocated value
            // This is because the allocator owning this memory is about
            // to die
            if ret_val.is_heap() {
                actor.report_error("", &format!(
                    "actor cannot return heap-allocated value of type {:?}, \
                    only primitive values can be returned",
                    ret_val.type_of()
                ), None);
            }

            ret_val
        });

        // Store the join handles and queue endpoints on the VM
        let mut vm_ref = parent.vm.lock().unwrap();
        vm_ref.threads.insert(actor_id, (parent_id, handle));
        vm_ref.actor_txs.insert(actor_id, actor_tx);
        drop(vm_ref);

        actor_id
    }

    // Wait for an actor to produce a result and return it.
    // Only the parent actor that spawned it may join it.
    pub fn join_actor(vm: &Arc<Mutex<VM>>, caller_id: u64, tid: u64) -> HostResult
    {
        // Check ownership before removing
        // Only the parent can join on a child actor
        let mut vm = vm.lock().unwrap();
        match vm.threads.get(&tid) {
            Some(&(parent_id, _)) if parent_id != caller_id => {
                error!("only the parent actor can join actor {}", tid);
            }
            None => error!("no actor with id {} to join, or it was already joined", tid),
            _ => {}
        }
        let (_, handle) = vm.threads.remove(&tid).unwrap();
        vm.actor_txs.remove(&tid);
        drop(vm);

        // Note: there is no need to copy data when joining,
        // because the actor sending the data is done running
        match handle.join() {
            Ok(val) => val.into(),

            // The actor reported its own error before dying, so there is
            // nothing useful to add here
            Err(_) => panic!("actor with id {} terminated with an error", tid)
        }
    }

    /// Mutable access to the program, e.g. to add code to it from the REPL
    pub fn prog_mut(&mut self) -> &mut Program
    {
        &mut self.prog
    }

    // Call a function in the main actor
    pub fn call(vm: &mut Arc<Mutex<VM>>, fun_id: FunId, args: Vec<Value>) -> Value
    {
        let mut actor = VM::new_main_actor(vm);
        actor.call(Value::fun(fun_id), &args)
    }

    // Create the main actor, which runs on the current thread
    pub fn new_main_actor(vm: &Arc<Mutex<VM>>) -> Actor
    {
        let vm_mutex = vm.clone();

        // Create a message queue for the actor
        let (queue_tx, queue_rx) = mpsc::sync_channel::<Message>(1024);

        // Create an allocator to send messages to the actor
        let msg_alloc = Arc::new(Mutex::new(Alloc::for_messages()));

        // Info needed to send the actor a message
        let actor_tx = ActorTx {
            sender: queue_tx,
            msg_alloc: Arc::downgrade(&msg_alloc),
        };

        // Assign an actor id
        // Store the queue endpoints on the VM
        let mut vm_ref = vm.lock().unwrap();
        let actor_id = vm_ref.next_actor_id;
        assert!(actor_id == 0);
        vm_ref.next_actor_id += 1;

        // Store the queue endpoint and message allocator on the VM
        vm_ref.actor_txs.insert(actor_id, actor_tx);

        // Initialize the global slots
        let globals = vec![Value::UNDEF; vm_ref.prog.num_globals as usize];

        drop(vm_ref);

        Actor::new(
            actor_id,
            None,
            vm_mutex,
            Alloc::new(),
            msg_alloc,
            queue_rx,
            globals,
        )
    }

    // Compile every function in a program without running it, which is
    // what --no-exec does to check that code generation works
    pub fn compile_all(prog: Program)
    {
        let fun_ids: Vec<FunId> = prog.funs.keys().copied().collect();
        let vm = VM::new(prog);
        let mut actor = VM::new_main_actor(&vm);

        for fun_id in fun_ids {
            actor.get_compiled_fun(&mut Value::fun(fun_id));
        }
    }

    /// Send a message to an actor without copying it to its message allocator
    pub fn send_nocopy(&self, actor_id: u64, msg: Value, size: usize) -> Result<(), ()>
    {
        let actor_tx = self.actor_txs.get(&actor_id).ok_or(())?;
        actor_tx.sender.send(Message { sender: 0, msg, size }).map_err(|_| ())
    }
}

#[cfg(test)]
mod tests
{
    use super::*;
    use crate::parser::parse_str;

    fn eval(s: &str) -> Value
    {
        dbg!(s);
        let mut prog = parse_str(s).unwrap();
        prog.resolve_syms().unwrap();
        let main_fn = prog.main_fn;
        let mut vm = VM::new(prog);
        VM::call(&mut vm, main_fn, vec![])
    }

    fn flonum(v: f64) -> Value
    {
        Value::try_flonum(v).unwrap()
    }

    fn eval_eq(s: &str, v: Value)
    {
        let val = eval(s);
        assert_eq!(val, v);
    }

    #[test]
    fn insn_size()
    {
        use std::mem::size_of;

        dbg!(size_of::<Value>());
        assert!(size_of::<Value>() == 8);

        dbg!(size_of::<Insn>());
        assert!(size_of::<Insn>() <= 24);

        dbg!(size_of::<ClassId>());
        assert!(size_of::<ClassId>() <= 4);
    }

    #[test]
    fn vm_new()
    {
        let prog = Program::new();
        let _vm = VM::new(prog);
    }

    #[test]
    fn empty_unit()
    {
        eval_eq("", Value::NIL);
    }

    #[test]
    fn simple_exprs()
    {
        eval_eq("return 77;", Value::fixnum(77));
        eval_eq("return -77;", Value::fixnum(-77));
        eval_eq("return 1 + 5;", Value::fixnum(6));
        eval_eq("return 5 - 3;", Value::fixnum(2));
        eval_eq("return 2 * 3 + 4;", Value::fixnum(10));
        eval_eq("return 5 + 2 * -2;", Value::fixnum(1));
        eval_eq("return 2 * 2 - 1;", Value::fixnum(3));
    }

    #[test]
    fn if_else()
    {
        eval_eq("if (true) return 1; return 2;", Value::fixnum(1));
        eval_eq("if (false) return 1; return 2;", Value::fixnum(2));
        eval_eq("if (true) return 77; else return 88;", Value::fixnum(77));
        eval_eq("if (false) return 77; else return 88;", Value::fixnum(88));
        eval_eq("if (3 < 5) return 1; return 2;", Value::fixnum(1));
    }

    #[test]
    fn logical_and()
    {
        eval_eq("if (false && false) return 1; else return 0;", Value::fixnum(0));
        eval_eq("if (false && true) return 1; else return 0;", Value::fixnum(0));
        eval_eq("if (true && false) return 1; else return 0;", Value::fixnum(0));
        eval_eq("if (true && true) return 1; else return 0;", Value::fixnum(1));
    }

    #[test]
    fn logical_or()
    {
        eval_eq("if (false || false) return 1; else return 0;", Value::fixnum(0));
        eval_eq("if (false || true) return 1; else return 0;", Value::fixnum(1));
        eval_eq("if (true || false) return 1; else return 0;", Value::fixnum(1));
        eval_eq("if (true || true) return 1; else return 0;", Value::fixnum(1));
    }

    #[test]
    fn let_expr()
    {
        eval_eq("let x = 1; return x;", Value::fixnum(1));
        eval_eq("let var x = 1; return x;", Value::fixnum(1));
        eval_eq("let x = 1; let y = 2; return x + y;", Value::fixnum(3));
    }

    #[test]
    fn inc_dec()
    {
        eval_eq("let var x = 10; --x; return x;", Value::fixnum(9));
    }

    #[test]
    fn assign()
    {
        eval_eq("let var x = 1; x = 2; return x;", Value::fixnum(2));
    }

    #[test]
    #[should_panic]
    fn assign_const()
    {
        eval("let x = 1; x = 2;");
    }

    #[test]
    fn assert()
    {
        eval("assert(1 != nil);");
        eval("assert(nil == nil);");
        eval("let x = 1; assert(x == 1);");
        eval("let x = 1; assert(x < 2);");
        eval("let var x = 1; x = x + 1; assert(x < 10);");
    }

    #[test]
    fn comparisons()
    {
        eval_eq("class F { init(s) {} } let o1 = F(); let o2 = F(); return o1 == o2;", Value::FALSE);
        eval_eq("class F { init(s) {} } let o1 = F(); let o2 = F(); return o1 != o2;", Value::TRUE);

        // Integer comparisons
        eval_eq("return 3 <= 5;", Value::TRUE);

        // String comparison
        eval_eq("return 'foo' == 'bar';", Value::FALSE);
        eval_eq("return 'foo' == 'foo';", Value::TRUE);
        eval_eq("return 'foo' != 'foo';", Value::FALSE);
    }

    #[test]
    fn ternary_expr()
    {
        eval_eq("return true? 1:2;", Value::fixnum(1));
        eval_eq("return false? 1:2;", Value::fixnum(2));
        eval_eq("let b = (1 < 5)? 1:2; return b;", Value::fixnum(1));
    }

    #[test]
    fn scope_shadow()
    {
        eval("let x = 1; { let x = x + 1; assert(x==2); } assert(x==1);");
    }

    #[test]
    fn while_loop()
    {
        eval_eq("let x = 1; while (false) {} return x;", Value::fixnum(1));
        eval_eq("let var x = 1; while (x < 10) { x = x + 1; } return x;", Value::fixnum(10));
    }

    #[test]
    fn for_loop()
    {
        eval("for (;;) break;");
        eval_eq("let x = 1; for (let var x = 0; x < 10; ++x) {} return x;", Value::fixnum(1));
        eval_eq("let var x = 0; for (let var i = 0; i < 10; ++i) { x = x + 2; } return x;", Value::fixnum(20));
        eval_eq("let var x = 0; for (let var i = 0; i < 10; ++i) { ++x; assert(x < 11); continue; } return x;", Value::fixnum(10));
    }

    #[test]
    fn fun_call()
    {
        eval_eq("fun f() { return 7; } return f();", Value::fixnum(7));
        eval_eq("fun f(x) { return x + 1; } return f(7);", Value::fixnum(8));
        eval_eq("fun f(a, b) { return a - b; } return f(7, 2);", Value::fixnum(5));

        // Global variable read
        eval_eq("let g = 3; fun f() { return g+1; } return f();", Value::fixnum(4));

        // Function calling another function
        eval_eq("fun a() { return 8; } fun b() { return a(); } return b();", Value::fixnum(8));
    }

    #[test]
    fn ret_clos()
    {
        // Function returning a closure
        eval_eq("fun a() { fun b() { return 33; } return b; } let f = a(); return f();", Value::fixnum(33));
    }

    #[test]
    fn capture_local()
    {
        // Captured function argument
        eval_eq("fun f(n) { return || n+1; } let g = f(7); return g();", Value::fixnum(8));

        // Capture local variable
        eval_eq("fun f(n) { let m = n+1; return || m+1; } let g = f(3); return g();", Value::fixnum(5));
        eval_eq("fun f(n) { let m = n+1; return |x| m+x; } let g = f(3); return g(4);", Value::fixnum(8));
    }

    #[test]
    fn counter_clos()
    {
        // Read mutable captured variable
        eval_eq("fun f() { let var n = 0; return || n; } let c = f(); return c();", Value::fixnum(0));

        // Write mutable captured variable
        eval_eq("fun f() { let var n = 0; return || { n = 1; return n; }; } let c = f(); return c();", Value::fixnum(1));

        // Counter
        eval_eq("fun f() { let var n = 0; return || { ++n; return n; }; } let c = f(); c(); return c();", Value::fixnum(2));
    }

    #[test]
    fn fact()
    {
        // Recursive factorial function
        eval_eq("fun f(n) { if (n < 2) return 1; return n * f(n-1); } return f(6);", Value::fixnum(720));
    }

    #[test]
    fn fib()
    {
        // Recursive fibonacci function
        eval_eq("fun f(n) { if (n < 2) return n; return f(n-1) + f(n-2); } return f(10);", Value::fixnum(55));
    }

    #[test]
    fn call_ahead()
    {
        // Call a function before its definition
        eval_eq("fun a() { return b(); } fun b() { return 7; } return a();", Value::fixnum(7));
    }

    #[test]
    fn mutual_rec()
    {
        // Mutual recursion
        eval_eq("fun a(n) { return b(n-1); } fun b(n) { if (n<1) return 0; return a(n-1); } return a(8);", Value::fixnum(0));
    }

    #[test]
    fn host_call()
    {
        eval_eq("return $actor_id();", Value::handle(HandleKind::Actor, 0));
        eval_eq("return $actor_parent();", Value::NIL);
        eval("return $print('hi');");
        eval("return $time_epoch();");
        eval("return $time_monotonic();");
        eval("return $actor_sleep(0.001);");
        eval("return $actor_sleep(0);");
    }

    #[test]
    fn actor_join_parent_only()
    {
        // A sibling cannot join another actor's child, and the failed join
        // must leave the real parent able to join it
        eval_eq(
            concat!(
                "let a = $actor_spawn(|| { $actor_recv(); return 42; });",
                "let b = $actor_spawn(|| {",
                "    let var failed = false;",
                "    try { $actor_join(a); } catch (e) { failed = true; }",
                "    return failed;",
                "});",
                "assert($actor_join(b) == true);",
                "$actor_send(a, 'go');",
                "return $actor_join(a);",
            ),
            Value::fixnum(42)
        );

        // A child cannot join its own parent
        eval_eq(
            concat!(
                "let mid = $actor_spawn(|| {",
                "    let child = $actor_spawn(|| {",
                "        let var failed = false;",
                "        try { $actor_join($actor_parent()); } catch (e) { failed = true; }",
                "        return failed;",
                "    });",
                "    return $actor_join(child);",
                "});",
                "return $actor_join(mid);",
            ),
            Value::TRUE
        );
    }

    #[test]
    fn actor_spawn()
    {
        eval_eq(
            concat!(
                "fun f() { return 77; }",
                "let id = $actor_spawn(f);",
                "let ret = $actor_join(id);",
                "return ret;",
            ),
            Value::fixnum(77)
        );
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn actor_join_rejects_int()
    {
        eval("$actor_join(12345);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn actor_send_rejects_int()
    {
        eval("$actor_send(0, 'hi');");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn net_close_rejects_actor_handle()
    {
        eval("$net_close($actor_id());");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn actor_join_twice()
    {
        eval("fun f() { return 1; } let id = $actor_spawn(f); $actor_join(id); $actor_join(id);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn int64_abs_overflow()
    {
        eval("return (1 << 63).abs();");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn float64_clip_bad_bounds()
    {
        eval("return 1.5.clip(2.0, 1.0);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn float64_ceil_infinite()
    {
        eval("return 1e999.ceil();");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn float64_floor_out_of_range()
    {
        eval("return 1e30.floor();");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn float64_trunc_nan()
    {
        eval("return (0.0 / 0.0).trunc();");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn float64_sign_nan()
    {
        eval("return (0.0 / 0.0).sign();");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn string_parse_int_bad_radix()
    {
        eval("return '10'.parse_int(1);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn string_from_codepoint_invalid()
    {
        eval("return String.from_codepoint(0xD800);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn string_byte_at_out_of_bounds()
    {
        eval("return 'abc'.byte_at(3);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn string_slice_out_of_bounds()
    {
        eval("return 'abc'.slice(1, 4);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn string_slice_start_after_end()
    {
        eval("return 'abc'.slice(2, 1);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn string_slice_not_char_boundary()
    {
        eval("return 'h\\u{E9}llo'.slice(0, 2);");
    }

    #[test]
    fn actor_send()
    {
        eval_eq(
            concat!(
                "fun f() { return $actor_recv() + 1; }",
                "let id = $actor_spawn(f);",
                "$actor_send(id, 1336);",
                "return $actor_join(id);",
            ),
            Value::fixnum(1337)
        );
    }

    #[test]
    fn actor_reads_global()
    {
        eval_eq(
            concat!(
                "let g = 33;",
                "fun f() { return g; }",
                "let id = $actor_spawn(f);",
                "return $actor_join(id);",
            ),
            Value::fixnum(33)
        );
    }

    #[test]
    fn actor_copy_obj()
    {
        // g and g2 should point to the same object after
        // globals are copied for the new actor
        eval_eq(
            concat!(
                "class F { init(s) {} }",
                "let g = F();",
                "let g2 = g;",
                "fun f() { return g == g2; }",
                "let id = $actor_spawn(f);",
                "return $actor_join(id);",
            ),
            Value::TRUE
        );
    }

    #[test]
    fn int64()
    {
        eval("let v = 15; assert(v.to_s() == '15');");
    }

    #[test]
    fn float64()
    {
        eval_eq("return 77.0 instanceof Float64;", Value::TRUE);
        eval_eq("return 4.0 + 1.0;", flonum(5.0));
        eval_eq("return 6.0 / 2.0;", flonum(3.0));
        eval_eq("return 4.0.sqrt();", flonum(2.0));
    }

    #[test]
    fn boxed_nums()
    {
        // Integers past the fixnum range are boxed, and behave the same
        eval_eq("return 4611686018427387903 + 1 == 4611686018427387904;", Value::TRUE);
        eval_eq("return -4611686018427387904 - 1 == -4611686018427387905;", Value::TRUE);
        eval_eq("return (1 << 62) >> 62;", Value::fixnum(1));
        eval_eq("return (4611686018427387904 & 0xFF) == 0;", Value::TRUE);
        eval_eq("let x = 4611686018427387904; return x.to_s().len;", Value::fixnum(19));

        // Doubles with no inline encoding are boxed
        eval_eq("let x = 1e300; return x * 1e-300;", flonum(1.0));
        eval_eq("return 1e-300 == 1e-300;", Value::TRUE);
        eval_eq("return 1e300 > 1e-300;", Value::TRUE);

        // Boxed and inline representations of the same number are equal
        eval_eq("return 4611686018427387904 == 4611686018427387904.0;", Value::TRUE);
        eval_eq("return 9007199254740993 == 9007199254740992.0;", Value::FALSE);
        eval_eq("return 9007199254740992.0 == 9007199254740993;", Value::FALSE);
        eval_eq("return 9223372036854775807 == 9223372036854775808.0;", Value::FALSE);
    }

    #[test]
    #[should_panic]
    fn int_overflow()
    {
        eval("return 4611686018427387904 * 4;");
    }

    #[test]
    fn shift_amount_range()
    {
        assert_eq!(shift_amount("lshift", 0), Ok(0));
        assert_eq!(shift_amount("lshift", 63), Ok(63));
        assert!(shift_amount("lshift", 64).is_err());
        assert!(shift_amount("rshift", -1).is_err());
        assert!(shift_amount("rshift", i64::MIN).is_err());
        assert!(shift_amount("rshift", 1 << 32).is_err());
    }

    // An amount out of range is reported as a runtime error, whose panic
    // is explicit, rather than tripping Rust's shift overflow check
    #[test]
    #[should_panic(expected = "explicit panic")]
    fn lshift_amount_too_big()
    {
        eval("let n = 64; return 1 << n;");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn lshift_amount_negative()
    {
        eval("let n = -1; return 1 << n;");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn rshift_amount_const()
    {
        eval("let x = 5; return x >> 64;");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn rshift_amount_boxed()
    {
        eval("let x = 1 << 62; return x >> 64;");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn rshift_mask_amount()
    {
        eval("let x = 0xABCD; return (x >> 64) & 0xFF;");
    }

    #[test]
    fn left_const_folding()
    {
        // Commutative left-hand integer constants fold into imm / bit_and_mask / rshift_mask
        eval_eq("let x = 7; return 10 + x;", Value::fixnum(17));
        eval_eq("let x = 7; return 3 * x;", Value::fixnum(21));
        eval_eq("let x = 7; return 10 - x;", Value::fixnum(3));
        eval_eq("let x = 2.5; return 1 + x == 3.5;", Value::TRUE);
        eval_eq("let x = 2.5; return 2 * x == 5.0;", Value::TRUE);
        eval_eq("let x = 0x1234; return 0xFF & x;", Value::fixnum(0x34));
        eval_eq("let x = 0x1234; return 0xFF & (x >> 8);", Value::fixnum(0x12));
        eval_eq("let x = 1 << 62; return (0xFF & x) == 0;", Value::TRUE);
    }

    #[test]
    fn strings()
    {
        eval_eq("return ''.len;", Value::fixnum(0));
        eval_eq("return 'hello'.len;", Value::fixnum(5));
        eval_eq("let s1 = 'foo'; let s2 = 'bar'; return s1 + s2 == 'foobar';", Value::TRUE);

        // Escape sequences
        eval_eq("return '\\x41' == 'A';", Value::TRUE);
        eval_eq("return '\\u{41}' == 'A';", Value::TRUE);
        eval_eq("return '\\u{FF}'.len;", Value::fixnum(2));
        eval_eq("return '\\u{FF}'.byte_at(1);", Value::fixnum(0xBF));
        eval_eq("return '\\u{1F600}'.len;", Value::fixnum(4));
        eval_eq("return '\\u{E9}' == String.from_codepoint(0xE9);", Value::TRUE);
    }

    #[test]
    fn dicts()
    {
        eval("let o = {};");
        eval("let o = { x: 1, y: 2 };");
        eval_eq("let o = { x: 1, y: 2 }; return o.x;", Value::fixnum(1));
        eval_eq("let o = { x: 1, y: 2 }; return o.x + o.y;", Value::fixnum(3));
        eval_eq("let o = { 'x': 77 }; return o.x;", Value::fixnum(77));
        eval_eq("let o = { 'foo bar': 5 }; return o['foo bar'];", Value::fixnum(5));
        eval_eq("let o = { x:5 }; o['x'] = 3; return o.x;", Value::fixnum(3));
        eval_eq("let o = { x:5 }; return o.has('x');", Value::TRUE);
    }

    #[test]
    fn dict_int_keys()
    {
        eval_eq("let d = {}; d[3] = 7; return d[3];", Value::fixnum(7));
        eval_eq("let d = {}; d[0] = 7; return d[0];", Value::fixnum(7));
        eval_eq("let d = {}; d[-5] = 1; return d.has(-5);", Value::TRUE);
        eval_eq("let d = {}; return d.has(0);", Value::FALSE);
        eval_eq("let d = {}; d[1] = 'a'; d['1'] = 'b'; return d.len;", Value::fixnum(2));
        eval_eq("let d = {}; d[1] = 2; d['1'] = 3; return d[1];", Value::fixnum(2));
        eval_eq("let d = { x: 1 }; d[1] = 2; return d.x + d[1];", Value::fixnum(3));
        eval_eq("let d = {}; d[1] = 2; return d.get_or(1, 0) + d.get_or(2, 0);", Value::fixnum(2));
        eval_eq("let d = {}; d[5] = 1; return d.keys()[0];", Value::fixnum(5));

        // Boxed integers are keys by value, whichever box they come in
        eval_eq("let d = {}; d[1 << 62] = 9; return d[(1 << 61) * 2];", Value::fixnum(9));
        eval_eq("let d = {}; d[1 << 62] = 9; d[(1 << 61) * 2] = 8; return d.len;", Value::fixnum(1));
    }

    #[test]
    #[should_panic]
    fn dict_missing_key()
    {
        eval("let v = {}.x;");
    }

    #[test]
    #[should_panic]
    fn dict_missing_int_key()
    {
        eval("let d = {}; d[1] = 1; let v = d[2];");
    }

    #[test]
    #[should_panic]
    fn dict_set_float_key()
    {
        eval("let d = {}; d[1.0] = 1;");
    }

    #[test]
    #[should_panic]
    fn dict_get_float_key()
    {
        eval("let d = {}; d[1] = 1; let v = d[1.0];");
    }

    #[test]
    #[should_panic]
    fn dict_has_float_key()
    {
        eval("let d = {}; d[1] = 1; let v = d.has(1.0);");
    }

    #[test]
    #[should_panic]
    fn dict_get_or_float_key()
    {
        eval("let d = {}; let v = d.get_or(1.0, 0);");
    }

    #[test]
    #[should_panic]
    fn dict_nil_key()
    {
        eval("let d = {}; d[nil] = 1;");
    }

    #[test]
    #[should_panic]
    fn dict_len_index_is_not_entry_count()
    {
        eval("let v = {}['len'];");
    }

    #[test]
    fn arrays()
    {
        eval("let a = [];");
        eval("let a = [1, 2, 3];");
        eval_eq("let a = [11, 22, 33]; return a[0];", Value::fixnum(11));
        eval_eq("let a = [11, 22, 33]; return a[2];", Value::fixnum(33));
        eval_eq("let a = [11, 22, 33]; a[2] = 44; return a[2];", Value::fixnum(44));
        eval_eq("let a = [11, 22, 33]; return a.len;", Value::fixnum(3));
        eval_eq("let a = [11, 22, 33]; a.push(44); return a.len;", Value::fixnum(4));
        eval_eq("let a = [11, 22]; a.insert(a.len, 33); return a[2];", Value::fixnum(33));
        eval_eq("let a = Array.with_size(5, nil); return a.len;", Value::fixnum(5));

        // The last index is in bounds and the one past it is not, however
        // much spare capacity the table happens to have
        eval_eq("let var a = []; a.push(11); a.push(22); return a[1];", Value::fixnum(22));
    }

    // Only the length bounds an array, never the capacity behind it. A
    // pop leaves a cleared slot in the spare capacity, and reading one
    // used to hand back the `undef` it holds
    #[test]
    #[should_panic]
    fn array_read_past_len()
    {
        eval("let var a = []; a.push(11); a.push(22); a.pop(); return a[1];");
    }

    #[test]
    #[should_panic]
    fn array_write_past_len()
    {
        eval("let var a = []; a.push(11); a.push(22); a.pop(); a[1] = 33;");
    }

    #[test]
    #[should_panic]
    fn array_read_past_capacity()
    {
        eval("let a = [11, 22, 33]; return a[5];");
    }

    #[test]
    #[should_panic]
    fn array_write_past_capacity()
    {
        eval("let a = [11, 22, 33]; a[5] = 44;");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn array_remove_past_len_is_a_host_error()
    {
        eval("[1, 2].remove(5);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn array_insert_past_len_is_a_host_error()
    {
        eval("[1, 2].insert(3, 0);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn array_pop_empty_is_a_host_error()
    {
        eval("[].pop();");
    }

    #[test]
    fn bytearray()
    {
        eval("let a = ByteArray.with_size(0);");
        eval("let a = ByteArray.with_size(1024); assert(a.len == 1024);");
        eval("let a = ByteArray.with_size(32); a.store_u32(0, 0xFF_FF_FF_FF);");
        eval("let a = ByteArray.with_size(32); a.store_u32(0, 0xFF_00_00_00); assert(a[0] == 0 && a[3] == 255);");
        eval("let a = ByteArray.with_size(32); a[11] = 77; assert(a[11] == 77);");

        // The last value that fits is readable, one element further is not
        eval("let a = ByteArray.with_size(8); a.store_u32(4, 7); assert(a.load_u32(4) == 7);");
        eval("let a = ByteArray.with_size(8); a.set_u32(1, 7); assert(a.get_u32(1) == 7);");
    }

    #[test]
    #[should_panic]
    fn bytearray_read_past_len()
    {
        eval("let a = ByteArray.with_size(4); return a[4];");
    }

    #[test]
    #[should_panic]
    fn bytearray_write_past_len()
    {
        eval("let a = ByteArray.with_size(4); a[4] = 1;");
    }

    // A wide access has to fit whole: the last three bytes of a
    // four-byte array are not a u32
    #[test]
    #[should_panic]
    fn bytearray_load_straddles_end()
    {
        eval("let a = ByteArray.with_size(4); return a.load_u32(1);");
    }

    #[test]
    #[should_panic]
    fn bytearray_store_straddles_end()
    {
        eval("let a = ByteArray.with_size(4); a.store_u32(1, 7);");
    }

    #[test]
    #[should_panic]
    fn bytearray_get_past_last_elem()
    {
        eval("let a = ByteArray.with_size(8); return a.get_u32(2);");
    }

    #[test]
    #[should_panic]
    fn bytearray_set_past_last_elem()
    {
        eval("let a = ByteArray.with_size(8); a.set_f32(2, 1.0);");
    }

    // One call site seeing a different kind of receiver each time, so its
    // host guard has to miss and be repatched. The expected string is
    // built from separate sites, which each run only once.
    #[test]
    fn host_guard_repatch()
    {
        eval_eq("
            let big = 1 << 61;
            let xs = [1, big, 2.5, \"s\", nil, 3, true, false, 4.5];
            let var s = \"\";
            for (let var i = 0; i < xs.len; ++i) s = s + xs[i].to_s() + \",\";
            let e = (1).to_s() + \",\" + big.to_s() + \",\" + (2.5).to_s() + \",\" +
                \"s\".to_s() + \",\" + nil.to_s() + \",\" + (3).to_s() + \",\" +
                true.to_s() + \",\" + false.to_s() + \",\" + (4.5).to_s() + \",\";
            return s == e;
        ", Value::TRUE);
    }

    // Boxed and unboxed integers pass the same guard
    #[test]
    fn host_guard_boxed_int()
    {
        eval_eq("
            let big = 1 << 61;
            let xs = [-1, -2, 0 - big, -3];
            let var s = 0;
            for (let var i = 0; i < xs.len; ++i) s = s + xs[i].abs();
            return s == big + 6;
        ", Value::TRUE);
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn bytearray_memcpy_overlap_is_a_host_error()
    {
        eval("let a = ByteArray.with_size(8); a.memcpy(2, a, 0, 4);");
    }

    #[test]
    #[should_panic(expected = "explicit panic")]
    fn bytearray_fill_past_end_is_a_host_error()
    {
        eval("let a = ByteArray.with_size(8); a.fill_u32(1, 2, 0);");
    }

    // A count this large multiplied by the element size wraps, so the
    // fill has to reject it without computing a byte count
    #[test]
    #[should_panic(expected = "explicit panic")]
    fn bytearray_fill_count_overflows_is_a_host_error()
    {
        eval("let a = ByteArray.with_size(8); a.fill_u32(0, 1 << 62, 0);");
    }

    #[test]
    fn classes()
    {
        eval("class Foo {}");
        eval("class Foo { init(self) {} }");
        eval("class Foo { init(self) { self.x = 1; } }");

        eval("class Foo { init(s) {} } let o = Foo();");
        eval("class Foo { init(s, a) {} } let o = Foo(1);");

        eval("class Foo { init(s) { s.x = 1; } } let o = Foo();");
        eval("class Foo { init(s, a) { s.x = a; } } let o = Foo(7);");

        eval_eq("class Foo { init(s) {} } return Foo() != nil;", Value::TRUE);

        // Inherited constructor
        eval_eq("class A { init(s, a) { s.x = a; } } class B extends A {} return B(3).x;", Value::fixnum(3));

        eval_eq("class Foo { init(s) { s.x = 1; } } let o = Foo(); return o.x;", Value::fixnum(1));
        eval_eq("class Foo { init(s, a) { s.x = a; } } let o = Foo(7); return o.x;", Value::fixnum(7));
        eval_eq("class Foo { init(s, a, b) { s.x = a; s.y = b; } } let o = Foo(5, 3); return o.x - o.y;", Value::fixnum(2));
        eval_eq("class C { init(s) { s.c = 0; } inc(s) { ++s.c; } } let o = C(); o.inc(); return o.c;", Value::fixnum(1));
    }

    #[test]
    #[should_panic]
    fn get_undef_field()
    {
        // The field x exists on the class but is not initialized
        eval("class F { init(s) {} g(s) { s.x = 3; } } let o = F(); o.x;");
    }

    #[test]
    #[should_panic]
    fn ctor_argc_mismatch()
    {
        // Passing an argument to a constructor that accepts none
        eval("class Foo { init(s) {} } let o = Foo(1);");
    }

    #[test]
    #[should_panic]
    fn no_ctor()
    {
        // Instantiating a class with no init method
        eval("class Foo {} let o = Foo();");
    }

    #[test]
    #[should_panic]
    fn no_ctor_arg()
    {
        // Passing an argument to a non-existent constructor
        eval("class Foo {} let o = Foo(1);");
    }

    #[test]
    fn instanceof()
    {
        eval_eq("class F {} return nil instanceof F;", Value::FALSE);
        eval_eq("class F { init(s) {} } let o = F(); return o instanceof F;", Value::TRUE);
        eval_eq("class F { init(s) {} } class G {} let o = F(); return o instanceof G;", Value::FALSE);
        eval_eq("class F { init(s) {} } return F() instanceof F;", Value::TRUE);

        // Inheritance, with the constructor inherited from A
        let classes = "class A { init(s) {} } class B extends A {} class C extends B {} class D extends A {}";
        eval_eq(&format!("{classes} return A() instanceof A;"), Value::TRUE);
        eval_eq(&format!("{classes} return B() instanceof A;"), Value::TRUE);
        eval_eq(&format!("{classes} return C() instanceof A;"), Value::TRUE);
        eval_eq(&format!("{classes} return C() instanceof B;"), Value::TRUE);
        eval_eq(&format!("{classes} return C() instanceof C;"), Value::TRUE);
        eval_eq(&format!("{classes} return A() instanceof B;"), Value::FALSE);
        eval_eq(&format!("{classes} return B() instanceof C;"), Value::FALSE);
        eval_eq(&format!("{classes} return D() instanceof B;"), Value::FALSE);
        eval_eq(&format!("{classes} return B() instanceof D;"), Value::FALSE);
        eval_eq(&format!("{classes} return nil instanceof A;"), Value::FALSE);
        eval_eq(&format!("{classes} return 5 instanceof A;"), Value::FALSE);

        // Core runtime classes
        eval_eq("return nil instanceof Int64;", Value::FALSE);
        eval_eq("return true instanceof Int64;", Value::FALSE);
        eval_eq("return 5 instanceof Int64;", Value::TRUE);
        eval_eq("return 77 instanceof String;", Value::FALSE);
        eval_eq("return 'foo' instanceof String;", Value::TRUE);
        eval_eq("return [] instanceof Array;", Value::TRUE);
        eval_eq("return {} instanceof Dict;", Value::TRUE);

        // Values without a class
        eval_eq("fun f() {} return f instanceof Int64;", Value::FALSE);
        eval_eq("class F {} fun f() {} return f instanceof F;", Value::FALSE);
        eval_eq("fun f() { let x = 1; let c = || x; return c instanceof Int64; } return f();", Value::FALSE);
    }

    #[test]
    fn try_catch_throw()
    {
        // Normal completion skips catch
        eval_eq("let var x = 1; try { x = 2; } catch (e) { x = 3; } return x;", Value::fixnum(2));

        // Direct throw and catch in same frame
        eval_eq("try { throw 42; } catch (e) { return e; }", Value::fixnum(42));
        eval_eq("try { throw nil; } catch (e) { return e; }", Value::NIL);
        eval_eq("try { throw true; } catch (e) { return e; }", Value::TRUE);

        // Catch without binding
        eval_eq("let var x = 0; try { throw 1; } catch { x = 7; } return x;", Value::fixnum(7));

        // Unwinding across function calls
        eval_eq(
            "fun c() { throw 99; } fun b() { c(); } fun a() { b(); } try { a(); } catch (e) { return e; }",
            Value::fixnum(99)
        );

        // Nested try/catch and rethrow
        eval_eq(
            "try { try { throw 10; } catch (e) { throw e + 5; } } catch (e) { return e; }",
            Value::fixnum(15)
        );
    }

    #[test]
    #[should_panic]
    fn uncaught_throw()
    {
        eval("fun boom() { throw 'fail'; } boom();");
    }

    #[test]
    #[should_panic]
    fn uncaught_rethrow()
    {
        eval("try { throw 1; } catch (e) { throw e; }");
    }

    #[test]
    fn runtime_errors_caught()
    {
        // Runtime errors produce an Error instance with msg, src_name, line_no and col_no
        eval_eq(
            "try {\n    let a = [1, 2];\n    let x = a[5];\n} catch (e) {\n    return (e instanceof Error) && (e.msg instanceof String) && (e.src_name instanceof String) && e.line_no == 3 && e.col_no > 0;\n}",
            Value::TRUE
        );

        // Arithmetic, type, call, assertion, and stack overflow errors
        eval_eq("try { let x = 1 + 'a'; } catch (e) { return e instanceof Error; }", Value::TRUE);
        eval_eq("try { let x = 1.idiv(0); } catch (e) { return e instanceof Error; }", Value::TRUE);
        eval_eq("try { assert(false); } catch (e) { return e instanceof Error; }", Value::TRUE);
        eval_eq("try { let f = 1; f(); } catch (e) { return e instanceof Error; }", Value::TRUE);
        eval_eq(
            "fun inf() { return inf(); } try { inf(); } catch (e) { return e instanceof Error; }",
            Value::TRUE
        );
    }

    #[test]
    #[should_panic]
    fn uncaught_rethrown_error()
    {
        eval("try { let x = 1.idiv(0); } catch (e) { throw e; }");
    }
}
