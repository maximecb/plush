use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use crate::lexer::{ParseError, SrcPos};
use crate::ast::*;
use crate::value::Value;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Decl
{
    // Global function
    Fun { id: FunId },

    // Class declaration
    Class { id: ClassId },

    // Global variable
    Global { idx: u32, mutable: bool },

    // Function argument
    Arg { idx: u32, src_fun: FunId },

    // Local variable in a function
    Local { idx: u32, src_fun: FunId, mutable: bool },

    // Variables from an outer function captured by the current closure
    Captured { idx: u32, mutable: bool },
}

impl Decl
{
    fn is_mutable(&self) -> bool
    {
        match *self {
            Decl::Fun { .. } => false,
            Decl::Class { .. } => false,
            Decl::Global { mutable, .. } => mutable,
            Decl::Arg { .. } => false,
            Decl::Local { mutable, .. } => mutable,
            Decl::Captured { mutable, .. } => mutable,
        }
    }
}

#[derive(Default)]
struct Scope
{
    decls: HashMap<String, Decl>,

    /// Next local variable slot index to assign
    /// this is only used for local variables
    next_idx: usize,
}

/// Represent an environment with multiple levels of scoping
#[derive(Default)]
pub struct Env
{
    scopes: Vec<Scope>,

    // Next global variable slot index to assign
    next_global_idx: u32,

    // Constructor calls, checked once inherited methods are resolved
    ctor_calls: Vec<CtorCall>,

    // Number of loops enclosing the current statement in the current function
    loop_depth: usize,

    // Whether we are currently resolving symbols inside the main unit
    in_main_unit: bool,
}

struct CtorCall
{
    class_id: ClassId,
    num_args: usize,
    pos: SrcPos,
}

impl Env
{
    /// Create an environment with the core classes defined
    pub fn new() -> Self
    {
        let mut env = Env::default();
        env.push_scope();

        env.define("Int64", Decl::Class { id: INT64_ID });
        env.define("Float64", Decl::Class { id: FLOAT64_ID });
        env.define("String", Decl::Class { id: STRING_ID });
        env.define("Array", Decl::Class { id: ARRAY_ID });
        env.define("ByteArray", Decl::Class { id: BYTEARRAY_ID });
        env.define("Dict", Decl::Class { id: DICT_ID });
        env.define("UIEvent", Decl::Class { id: UIEVENT_ID });
        env.define("AudioNeeded", Decl::Class { id: AUDIO_NEEDED_ID });
        env.define("AudioData", Decl::Class { id: AUDIO_DATA_ID });
        env.define("Error", Decl::Class { id: ERROR_ID });

        env
    }

    fn push_scope(&mut self)
    {
        let num_scopes = self.scopes.len();
        let mut new_scope = Scope::default();

        if num_scopes > 0 {
            new_scope.next_idx = self.scopes[num_scopes - 1].next_idx;
        }

        self.scopes.push(new_scope);
    }

    fn pop_scope(&mut self)
    {
        self.scopes.pop();
    }

    /// Check if we already have a definition for a local with a given name
    fn has_local(&self, name: &str) -> bool
    {
        let num_scopes = self.scopes.len();
        let top_scope = &self.scopes[num_scopes - 1];
        return top_scope.decls.get(name).is_some();
    }

    /// Define a new local variable in the current scope
    fn define_local(&mut self, name: &str, mutable: bool, fun: &mut Function) -> Decl
    {
        let num_scopes = self.scopes.len();
        let top_scope = &mut self.scopes[num_scopes - 1];

        let decl = if fun.is_unit {
            let global_idx = self.next_global_idx as u32;
            self.next_global_idx += 1;

            Decl::Global {
                idx: global_idx,
                mutable,
            }
        } else {
            let local_idx = top_scope.next_idx as u32;
            top_scope.next_idx += 1;
            if top_scope.next_idx > fun.num_locals {
                fun.num_locals = top_scope.next_idx;
            }

            Decl::Local {
                idx: local_idx,
                src_fun: fun.id,
                mutable,
            }
        };

        assert!(top_scope.decls.get(name).is_none());
        top_scope.decls.insert(name.to_string(), decl.clone());
        decl
    }

    /// Define a new entity in the current scope
    fn define(&mut self, name: &str, decl: Decl) -> Decl
    {
        let num_scopes = self.scopes.len();
        let top_scope = &mut self.scopes[num_scopes - 1];

        assert!(
            top_scope.decls.get(name).is_none(),
            "two declarations with name \"{}\"",
            name
        );

        top_scope.decls.insert(name.to_string(), decl.clone());

        decl
    }

    fn lookup(&self, name: &str) -> Option<Decl>
    {
        let top_idx = self.scopes.len() - 1;

        for idx in (0..=top_idx).rev() {

            let scope = &self.scopes[idx];

            if let Some(decl) = scope.decls.get(name) {
                return Some(decl.clone());
            }
        }

        return None;
    }
}

impl Program
{
    pub fn resolve_syms(&mut self) -> Result<(), ParseError>
    {
        let mut env = Env::new();
        env.next_global_idx = self.num_globals;

        // For each unit in the program
        let unit_paths: Vec<String> = self.units.keys().cloned().collect();
        for full_path in unit_paths {
            let mut unit = std::mem::take(self.units.get_mut(&full_path).unwrap());
            unit.resolve_syms(self, &mut env)?;
            *self.units.get_mut(&full_path).unwrap() = unit;
        }

        // Set the number of globals
        self.num_globals = env.next_global_idx;

        let class_ids = self.classes.keys().cloned().collect();
        self.resolve_inheritance(class_ids)?;
        self.check_ctor_calls(std::mem::take(&mut env.ctor_calls))
    }

    /// Resolve symbols for a unit entered in the REPL. The unit sees the
    /// declarations of previous units, and its own top-level declarations
    /// are kept in the environment, shadowing earlier ones
    pub fn resolve_repl_unit(&mut self, unit_key: &str, env: &mut Env) -> Result<(), ParseError>
    {
        let mut unit = std::mem::take(self.units.get_mut(unit_key).unwrap());

        env.next_global_idx = self.num_globals;
        env.loop_depth = 0;
        let base_scopes = env.scopes.len();
        let result = unit.resolve_repl_syms(self, env);
        self.num_globals = env.next_global_idx;

        // Take the scopes pushed for this unit off the environment
        let scopes = env.scopes.split_off(base_scopes);

        let class_ids = unit.classes.values().cloned().collect();
        *self.units.get_mut(unit_key).unwrap() = unit;
        let ctor_calls = std::mem::take(&mut env.ctor_calls);
        result?;
        self.resolve_inheritance(class_ids)?;
        self.check_ctor_calls(ctor_calls)?;

        // Merge the new declarations into the base scope
        let base_scope = &mut env.scopes[base_scopes - 1];
        for scope in scopes {
            base_scope.decls.extend(scope.decls);
        }

        Ok(())
    }

    /// Check that each constructor call targets a class with an init
    /// method, its own or inherited, and passes it the right arguments
    fn check_ctor_calls(&self, ctor_calls: Vec<CtorCall>) -> Result<(), ParseError>
    {
        for call in ctor_calls {
            let class = &self.classes[&call.class_id];

            let init_id = match class.methods.get("init") {
                Some(init_id) => init_id,
                None => {
                    return ParseError::with_pos(
                        &format!("class `{}` has no init method and cannot be instantiated", class.name),
                        &call.pos
                    );
                }
            };

            if call.num_args + 1 != self.funs[init_id].params.len() {
                return ParseError::with_pos(
                    &format!("argument mismatch in call to constructor of class `{}`", class.name),
                    &call.pos
                );
            }
        }

        Ok(())
    }

    /// Copy inherited methods and fields into the given classes. Classes
    /// outside of this set are assumed to have been processed already
    fn resolve_inheritance(&mut self, class_ids: Vec<ClassId>) -> Result<(), ParseError>
    {
        // Recursively process the inheritance chain for a given class
        fn process(
            class_id: ClassId,
            classes: &mut HashMap<ClassId, Class>,
            pending: &mut HashSet<ClassId>,
            lineage: &mut HashSet<ClassId>,
        ) -> Result<(), ParseError>
        {
            // If this class has already been processed, nothing to do
            if !pending.contains(&class_id) {
                return Ok(());
            }

            // If we run into an inheritance loop
            if lineage.contains(&class_id) {
                return ParseError::with_pos(
                    &format!(
                        "class symbol `{}` is part of a circular inheritance loop",
                        classes[&class_id].name
                    ),
                    &classes[&class_id].pos
                );
            }

            let parent_id = classes[&class_id].parent_id;

            // If this class has no parent, nothing to do
            if parent_id == ClassId::default() {
                pending.remove(&class_id);
                return Ok(());
            }

            // Process the parent class first
            lineage.insert(class_id);
            process(parent_id, classes, pending, lineage)?;

            // Clone the methods and fields of the parent
            let parent = classes.get_mut(&parent_id).unwrap();
            parent.has_children = true;
            let mut parent_methods = parent.methods.clone();
            let mut parent_fields = parent.fields.clone();

            let class = classes.get_mut(&class_id).unwrap();

            // Extend the set of parent methods
            parent_methods.extend(class.methods.clone());

            // Extend the set of parent fields
            for (field_name, _) in &class.fields {
                if parent_fields.contains_key(field_name) {
                    continue;
                }

                parent_fields.insert(
                    field_name.to_string(),
                    parent_fields.len()
                );
            }

            class.methods = parent_methods;
            class.fields = parent_fields;

            // Mark this class as processed
            pending.remove(&class_id);

            Ok(())
        }

        // Set of classes that have yet to be processed
        let mut pending: HashSet<ClassId> = class_ids.iter().cloned().collect();

        // Process each class and its ancestors
        for class_id in class_ids {
            process(
                class_id,
                &mut self.classes,
                &mut pending,
                &mut HashSet::default(),
            )?;
        }

        Ok(())
    }
}

impl Unit
{
    /// Resolve symbols for a regular unit.
    /// Wildcard imports live in an outer scope so local declarations and
    /// explicit imports can shadow them, while explicit imports, local
    /// classes, and top-level let/fun share one scope so collisions fail.
    fn resolve_syms(&mut self, prog: &mut Program, env: &mut Env) -> Result<(), ParseError>
    {
        env.in_main_unit = self.unit_fn == prog.main_fn;
        env.push_scope();
        self.define_wildcard_imports(prog, env)?;

        env.push_scope();
        self.define_explicit_imports_and_classes(prog, env)?;

        // Resolve the unit body directly in the unit scope
        let mut unit_fn = std::mem::take(prog.funs.get_mut(&self.unit_fn).unwrap());
        let mut body = std::mem::take(&mut unit_fn.body);
        let result = match body.stmt.as_mut() {
            Stmt::Block(stmts) => resolve_block(stmts, prog, &mut unit_fn, env),
            _ => unreachable!(),
        };
        unit_fn.body = body;
        *prog.funs.get_mut(&self.unit_fn).unwrap() = unit_fn;

        env.pop_scope();
        env.pop_scope();

        result
    }

    /// Resolve symbols for a REPL unit, leaving the scopes holding its
    /// declarations on the environment
    fn resolve_repl_syms(&mut self, prog: &mut Program, env: &mut Env) -> Result<(), ParseError>
    {
        env.in_main_unit = self.unit_fn == prog.main_fn;
        env.push_scope();
        self.define_wildcard_imports(prog, env)?;

        env.push_scope();
        self.define_explicit_imports_and_classes(prog, env)?;

        let mut unit_fn = std::mem::take(prog.funs.get_mut(&self.unit_fn).unwrap());
        let mut body = std::mem::take(&mut unit_fn.body);

        // Resolve the top-level statements in the unit scope,
        // leaving the scopes on the environment for the caller to merge
        let result = match body.stmt.as_mut() {
            Stmt::Block(stmts) => resolve_block(stmts, prog, &mut unit_fn, env),
            _ => unreachable!(),
        };

        unit_fn.body = body;
        *prog.funs.get_mut(&self.unit_fn).unwrap() = unit_fn;

        result
    }

    /// Define wildcard-imported symbols (`from m import *;`) in the current scope
    fn define_wildcard_imports(&self, prog: &Program, env: &mut Env) -> Result<(), ParseError>
    {
        for import in &self.imports {
            if !import.import_all {
                continue;
            }

            let unit = &prog.units[&import.full_path];
            for (symbol, decl) in &unit.exports {
                if env.has_local(symbol) {
                    return ParseError::with_pos(
                        &format!("duplicate imported symbol `{}`", symbol),
                        &import.pos
                    );
                }
                env.define(symbol, *decl);
            }
        }

        Ok(())
    }

    /// Define explicitly imported symbols and local classes in the unit scope
    fn define_explicit_imports_and_classes(&self, prog: &Program, env: &mut Env) -> Result<(), ParseError>
    {
        for import in &self.imports {
            let unit = &prog.units[&import.full_path];

            for symbol in &import.symbols {
                if let Some(decl) = unit.exports.get(symbol) {
                    if env.has_local(symbol) {
                        return ParseError::with_pos(
                            &format!("duplicate imported symbol `{}`", symbol),
                            &import.pos
                        );
                    }
                    env.define(symbol, *decl);
                    continue;
                }

                // The symbol is missing, provide a reason why
                let msg = if unit.private.contains(symbol) {
                    format!("symbol `{}` is not exported by imported unit", symbol)
                } else {
                    format!("symbol `{}` not defined by imported unit", symbol)
                };

                return ParseError::with_pos(&msg, &import.pos);
            }
        }

        // Create definitions for the classes in this unit
        for (name, id) in &self.classes {
            if env.has_local(name) {
                return ParseError::with_pos(
                    &format!("class `{}` collides with an imported symbol", name),
                    &prog.classes[id].pos
                );
            }
            env.define(name, Decl::Class { id: *id });
        }

        Ok(())
    }
}

/// Resolve the statements of a block in the current scope
fn resolve_block(
    stmts: &mut Vec<StmtBox>,
    prog: &mut Program,
    fun: &mut Function,
    env: &mut Env
) -> Result<(), ParseError>
{
    // Pre-declare functions before symbols are resolved
    // This allows referencing functions before their definition occurs
    for stmt in stmts.iter_mut() {
        if let Stmt::Let { mutable, var_name, init_expr, ref mut decl } = stmt.stmt.as_mut() {
            if let Expr::Fun { fun_id, .. } = init_expr.expr.as_ref() {
                if env.has_local(var_name) {
                    return ParseError::with_pos(
                        &format!("duplicate declaration of `{}`", var_name),
                        &stmt.pos
                    );
                }

                let new_decl = if fun.is_unit && !*mutable {
                    env.define(var_name, Decl::Fun { id: *fun_id })
                } else {
                    env.define_local(var_name, *mutable, fun)
                };

                *decl = Some(new_decl)
            }
        }
    }

    for stmt in stmts {
        stmt.resolve_syms(prog, fun, env)?;
    }

    Ok(())
}

impl Function
{
    fn resolve_syms(&mut self, prog: &mut Program, env: &mut Env) -> Result<(), ParseError>
    {
        env.push_scope();

        // Declare the function arguments
        for (idx, param_name) in self.params.iter().enumerate() {
            let decl = Decl::Arg {
                idx: idx as u32,
                src_fun: self.id
            };
            env.define(param_name, decl);
        }

        // Loops outside this function can't be targeted by break/continue
        let outer_loop_depth = std::mem::replace(&mut env.loop_depth, 0);

        let mut body = std::mem::take(&mut self.body);
        body.resolve_syms(prog, self, env)?;
        self.body = body;

        env.loop_depth = outer_loop_depth;
        env.pop_scope();

        Ok(())
    }
}

impl StmtBox
{
    fn resolve_syms(
        &mut self,
        prog: &mut Program,
        fun: &mut Function,
        env: &mut Env
    ) -> Result<(), ParseError>
    {
        match self.stmt.as_mut() {
            Stmt::Break | Stmt::Continue => {
                if env.loop_depth == 0 {
                    let keyword = if matches!(self.stmt.as_ref(), Stmt::Break) { "break" } else { "continue" };
                    return ParseError::with_pos(
                        &format!("`{}` outside of a loop", keyword),
                        &self.pos
                    );
                }
            }

            Stmt::Return(expr) => {
                expr.resolve_syms(prog, fun, env)?;
            }

            Stmt::Throw(expr) => {
                expr.resolve_syms(prog, fun, env)?;
            }

            Stmt::Try { try_stmt, catch_var, catch_decl, catch_stmt } => {
                try_stmt.resolve_syms(prog, fun, env)?;

                // Bind the immutable catch variable in a scope around the catch block
                env.push_scope();
                if let Some(var_name) = catch_var {
                    *catch_decl = Some(env.define_local(var_name, false, fun));
                }
                catch_stmt.resolve_syms(prog, fun, env)?;
                env.pop_scope();
            }

            Stmt::Expr(expr) => {
                expr.resolve_syms(prog, fun, env)?;
            }

            Stmt::Assign { lhs, rhs } => {
                lhs.resolve_syms(prog, fun, env)?;
                rhs.resolve_syms(prog, fun, env)?;

                match lhs.expr.as_ref() {
                    Expr::Ref { name, decl } => {
                        if !decl.is_mutable() {
                            return ParseError::with_pos(
                                &format!("assignment to immutable variable `{}`, use `let var` to declare mutable variables", name),
                                &self.pos
                            );
                        }
                    }

                    Expr::Member { base, field } => {
                        // Only register a field on the enclosing class when
                        // assigning to its own receiver (arg 0), not to
                        // another object or dict
                        if let Expr::Ref { decl: Decl::Arg { idx: 0, src_fun }, .. } = base.expr.as_ref() {
                            if *src_fun == fun.id {
                                if let Some(class) = prog.classes.get_mut(&fun.class_id) {
                                    class.reg_field(field);

                                    if class.fields.len() > u16::MAX.into() {
                                        return ParseError::with_pos(
                                            &format!("too many fields in class `{}`", class.name),
                                            &self.pos
                                        );
                                    }
                                }
                            }
                        }
                    }

                    _ => {}
                }
            }

            Stmt::Block(stmts) => {
                env.push_scope();
                resolve_block(stmts, prog, fun, env)?;
                env.pop_scope();
            }

            Stmt::If { test_expr, then_stmt, else_stmt } => {
                test_expr.resolve_syms(prog, fun, env)?;
                then_stmt.resolve_syms(prog, fun, env)?;

                if let Some(else_stmt) = else_stmt.as_mut() {
                    else_stmt.resolve_syms(prog, fun, env)?;
                }
            }

            Stmt::For { init_stmt, test_expr, incr_stmt, body_stmt } => {
                env.push_scope();
                init_stmt.resolve_syms(prog, fun, env)?;
                test_expr.resolve_syms(prog, fun, env)?;
                env.loop_depth += 1;
                incr_stmt.resolve_syms(prog, fun, env)?;
                body_stmt.resolve_syms(prog, fun, env)?;
                env.loop_depth -= 1;
                env.pop_scope();
            }

            Stmt::Assert { test_expr } => {
                test_expr.resolve_syms(prog, fun, env)?;
            }

            // Variable declaration
            Stmt::Let { mutable, var_name, init_expr, decl } => {
                init_expr.resolve_syms(prog, fun, env)?;

                match init_expr.expr.as_ref() {
                    // Functions have already been pre-declared
                    Expr::Fun { .. } => {}

                    // Variable declaration
                    _ => {
                        if env.has_local(var_name) {
                            return ParseError::with_pos(
                                &format!("local variable with name `{}` already exists", var_name),
                                &self.pos
                            );
                        }

                        // If there is already a declaration associated with this variable,
                        // this is the case for immutable globals
                        if let Some(decl) = decl.as_mut() {
                            env.define(var_name, *decl);
                        } else {
                            *decl = Some(env.define_local(var_name, *mutable, fun));
                        }
                    }
                }
            }

            // Class declaration
            Stmt::ClassDecl { class_id } => {
                let class = prog.classes.get_mut(class_id).unwrap();

                // If this class has a parent, try to resolve its class id
                if let Some(class_name) = &class.parent_name {
                    if let Some(Decl::Class { id, .. }) = env.lookup(class_name) {
                        class.parent_id = id;
                    } else {
                        return ParseError::with_pos(
                            &format!("could not resolve parent class name `{}`", class_name),
                            &self.pos
                        );
                    }
                }

                let method_ids: Vec<FunId> = class.methods.values().copied().collect();

                for fun_id in method_ids {
                    let mut fun = std::mem::take(prog.funs.get_mut(&fun_id).unwrap());
                    // We may need to know the parameter count of the init function
                    prog.funs.get_mut(&fun_id).unwrap().params = fun.params.clone();
                    fun.resolve_syms(prog, env)?;
                    prog.funs.insert(fun_id, fun);
                }
            }

            //_ => todo!()
        }

        Ok(())
    }
}

impl ExprBox
{
    fn resolve_syms(
        &mut self,
        prog: &mut Program,
        fun: &mut Function,
        env: &mut Env
    ) -> Result<(), ParseError>
    {
        match self.expr.as_mut() {
            Expr::Nil { .. } => {}
            Expr::True { .. } => {}
            Expr::False { .. } => {}
            Expr::Int64 { .. } => {}
            Expr::Float64 { .. } => {}
            Expr::String { .. } => {}
            Expr::HostFn { .. } => {}
            Expr::ByteArray(_) => {}

            Expr::Array { exprs, .. } => {
                for expr in exprs {
                    expr.resolve_syms(prog, fun, env)?;
                }
            }

            Expr::Dict { pairs, .. } => {
                for (_, expr) in pairs {
                    expr.resolve_syms(prog, fun, env)?;
                }
            }

            Expr::Ident(name) => {
                //dbg!(&name);

                if let Some(decl) = env.lookup(name) {
                    // If this variable comes from another function,
                    // then it must be captured as a closure variable
                    let decl = match decl {
                        Decl::Arg { src_fun, .. } |
                        Decl::Local { src_fun, .. }
                        if src_fun != fun.id => {
                            // Register and get an index for the captured variable
                            let cell_idx = fun.reg_captured(&decl);

                            // Identify this as a captured closure variable
                            Decl::Captured {
                                idx: cell_idx,
                                mutable: decl.is_mutable()
                            }
                        },
                        _ => decl
                    };

                    *(self.expr) = Expr::Ref {
                        name: name.clone(),
                        decl
                    };
                }
                else
                {
                    if name == "null" {
                        return ParseError::with_pos(
                            "there is no `null` value in plush, use `nil` instead",
                            &self.pos
                        );
                    }

                    return ParseError::with_pos(
                        &format!("reference to unknown identifier `{}`", name),
                        &self.pos
                    );
                }
            }

            Expr::HostConst(name) => {
                if let Some(expr) = crate::host::get_host_const(name, env.in_main_unit) {
                    *self.expr = expr;
                } else if crate::host::HostFnId::from_name(name).is_some() {
                    return ParseError::with_pos(
                        &format!(
                            "host function `${}` cannot be used as a value, it must be called directly",
                            name
                        ),
                        &self.pos
                    );
                } else {
                    return ParseError::with_pos(
                        &format!("unknown host constant `{}`", name),
                        &self.pos
                    );
                }
            }

            Expr::Ref { .. } => {}

            Expr::Index { base, index } => {
                base.resolve_syms(prog, fun, env)?;
                index.resolve_syms(prog, fun, env)?;
            }

            Expr::Member { base, field: _ } => {
                base.resolve_syms(prog, fun, env)?;
            }

            Expr::InstanceOf { val, class_name, class_id } => {
                val.resolve_syms(prog, fun, env)?;

                if let Some(Decl::Class { id }) = env.lookup(class_name) {
                    *class_id = id;
                } else {
                    return ParseError::with_pos(
                        &format!("could not match class name `{}` for instanceof", class_name),
                        &self.pos
                    );
                }
            }

            Expr::Unary { op: _, child, .. } => {
                child.resolve_syms(prog, fun, env)?;
            }

            Expr::Binary { lhs, rhs, .. } => {
                lhs.resolve_syms(prog, fun, env)?;
                rhs.resolve_syms(prog, fun, env)?;
            }

            Expr::Ternary { test_expr, then_expr, else_expr, .. } => {
                test_expr.resolve_syms(prog, fun, env)?;
                then_expr.resolve_syms(prog, fun, env)?;
                else_expr.resolve_syms(prog, fun, env)?;
            }

            Expr::Call { callee, args, .. } => {
                // Host functions are only resolved in direct callee position,
                // never as standalone values
                if let Expr::HostConst(name) = callee.expr.as_ref() {
                    if let Some(host_fn_id) = crate::host::HostFnId::from_name(name) {
                        *callee.expr = Expr::HostFn(host_fn_id);
                    } else {
                        callee.resolve_syms(prog, fun, env)?;
                    }
                } else {
                    callee.resolve_syms(prog, fun, env)?;
                }

                match callee.expr.as_ref() {
                    // New class instance
                    Expr::Ref { decl: Decl::Class { id }, name } => {
                        match prog.classes.get(id) {
                            // If this is a core class with no definition
                            None => {
                                return ParseError::with_pos(
                                    &format!("cannot instantiate core class `{}` via constructor call", name),
                                    &callee.pos
                                );
                            },

                            Some(_) => {
                                env.ctor_calls.push(CtorCall {
                                    class_id: *id,
                                    num_args: args.len(),
                                    pos: callee.pos,
                                });
                            }
                        }
                    }

                    // If the callee is a host function, check the arity
                    Expr::HostFn(host_fn) => {
                        let host_fn = host_fn.get();
                        if host_fn.num_params() != args.len() {
                            return ParseError::with_pos(
                                &format!(
                                    "incorrect argument count for host function `{}`, expected {}, got {}",
                                    host_fn.name,
                                    host_fn.num_params(),
                                    args.len()
                                ),
                                &callee.pos
                            );
                        }
                    }

                    // If this is a call to a method of a class
                    Expr::Member { base, field } => {
                        if let Expr::Ref { decl: Decl::Class { id }, name } = base.expr.as_ref() {
                            // Try to lookup the class
                            match prog.classes.get(id) {
                                // A core class has no definition to look in.
                                // Its static methods come from the runtime,
                                // and codegen calls them directly, so the
                                // arity has to be settled here
                                None => {
                                    let host_fn = match crate::libcore::get_method(Value::class(*id), field) {
                                        Some(host_fn) => host_fn.get(),
                                        None => {
                                            return ParseError::with_pos(
                                                &format!("method `{}` not found on class `{}`", field, name),
                                                &callee.pos
                                            );
                                        }
                                    };

                                    // The class itself is passed as self, so
                                    // it takes one of the parameters
                                    if host_fn.num_params() != args.len() + 1 {
                                        return ParseError::with_pos(
                                            &format!(
                                                "incorrect argument count for method `{}` of class `{}`, expected {}, got {}",
                                                field,
                                                name,
                                                host_fn.num_params() - 1,
                                                args.len()
                                            ),
                                            &callee.pos
                                        );
                                    }
                                },

                                Some(class) => {
                                    let fun_id = match class.methods.get(field) {
                                        Some(fun) => fun,
                                        None => {
                                            return ParseError::with_pos(
                                                &format!("method `{}` not found on class `{}`", field, name),
                                                &callee.pos
                                            );
                                        }
                                    };

                                    if args.len() != prog.funs[fun_id].params.len() {
                                        return ParseError::with_pos(
                                            &format!("argument mismatch in call to class method `{}`", field),
                                            &callee.pos
                                        );
                                    }

                                    // Replace the callee to make this a direct call to the function
                                    *callee.expr.as_mut() = Expr::Ref { decl: Decl::Fun { id: *fun_id }, name: field.clone() };
                                }
                            }
                        }
                    }

                    _ => {}
                }

                for arg in args.iter_mut() {
                    arg.resolve_syms(prog, fun, env)?;
                }
            }

            Expr::Fun { fun_id, captured } => {
                // Resolve symbols in the nested function
                let mut child_fun = std::mem::take(prog.funs.get_mut(fun_id).unwrap());
                child_fun.resolve_syms(prog, env)?;

                // We need to copy captured entries on the function expression but
                // we also need to make sure that this array is in the correct order
                let mut entries: Vec<(Decl, u32)> = child_fun.captured.clone().into_iter().collect();
                entries.sort_by_key(|&(_, idx)| idx);

                // For each variable captured by the nested function
                for (decl, _) in entries {
                    let source = match decl {
                        // A variable from an outer function lives in this
                        // closure, so the child reads this closure's slot
                        Decl::Arg { src_fun, .. } |
                        Decl::Local { src_fun, .. } if src_fun != fun.id => {
                            let idx = fun.reg_captured(&decl);
                            Decl::Captured {
                                idx,
                                mutable: decl.is_mutable()
                            }
                        },

                        // If the variable is a mutable local from this function,
                        // register it as escaping and needing a mutable closure cell
                        Decl::Local { src_fun, mutable: true, .. } if src_fun == fun.id => {
                            fun.escaping.insert(decl);
                            decl
                        },

                        _ => decl
                    };

                    captured.push(source);
                }

                // Put the child function back in place
                *prog.funs.get_mut(fun_id).unwrap() = child_fun;
            }

            //_ => todo!("{:?}", self)
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests
{

    use crate::lexer::Lexer;
    use crate::parser::parse_program;

    fn succeeds(src: &str)
    {
        dbg!(src);
        let mut input = Lexer::new(&src, "src").unwrap();
        let mut prog = parse_program(&mut input).unwrap();
        prog.resolve_syms().unwrap();
    }

    fn fails(src: &str)
    {
        dbg!(src);
        let mut input = Lexer::new(&src, "src").unwrap();
        let mut prog = parse_program(&mut input).unwrap();
        assert!(prog.resolve_syms().is_err());
    }

    #[test]
    fn basics()
    {
        succeeds("");
        succeeds("let foo = || {};");
        succeeds("fun foo(a) { return a; }");

        // Local variables
        succeeds("fun main() { let a = 0; }");
        succeeds("fun foo(a) { let a = 0; }");

        // Infix expressions
        succeeds("fun foo(a, b) { return a + b; }");

        // Two functions with the same parameter name
        succeeds("fun foo(a) {} fun bar(a) {}");

        // Reference to global
        succeeds("let g = 1; fun foo() { return g; }");

        // Undefined local
        fails("fun foo() { return g; }")
    }

    #[test]
    fn globals()
    {
        succeeds("let g = 5; fun main() { return g; }");
        succeeds("let g = 5; fun main() { return g + 1; }");
        succeeds("let global_str = \"foo\"; fun main() {}");

        // Undefined global
        fails("return g;");
    }

    #[test]
    fn immutable()
    {
        succeeds("let var g = 5; g = 6;");
        succeeds("let var f = || {}; f = 6;");

        fails("let g = 5; g = 6;");
        fails("fun f() {} f = 6;");
    }

    #[test]
    fn keywords()
    {
        fails("letx = 1;");
    }

    #[test]
    fn calls()
    {
        succeeds("fun foo() {} fun main() { foo(); }");
    }

    #[test]
    fn host_constants()
    {
        succeeds("$println(123);");
        succeeds("let main_unit = $MAIN_UNIT; fun f() { return $MAIN_UNIT; }");

        let mut input = Lexer::new("let x = 1;\n$unknown_host_function();", "src").unwrap();
        let mut prog = parse_program(&mut input).unwrap();
        let err = prog.resolve_syms().unwrap_err();
        assert_eq!(err.msg, "unknown host constant `unknown_host_function`");
        assert_eq!(err.pos.line_no(), 2);
        assert_eq!(err.pos.col_no(), 1);

        fails("let f = $unknown_host_function;");

        // Host functions cannot be used as first-class values
        let mut input = Lexer::new("let r = $fs_read_file_utf8;", "src").unwrap();
        let mut prog = parse_program(&mut input).unwrap();
        let err = prog.resolve_syms().unwrap_err();
        assert_eq!(
            err.msg,
            "host function `$fs_read_file_utf8` cannot be used as a value, it must be called directly"
        );

        fails("let f = $println; f(1);");
        fails("fun apply(f, x) { f(x); } apply($println, 1);");
        fails("let a = [$println];");
        fails("fun f() { return $println; }");
        fails("(true ? $println : $print)(1);");
    }

    #[test]
    fn no_ctor()
    {
        fails("Array();");
        fails("Error();");
        fails("class Foo {} Foo();");
        fails("class Foo { bar(self) {} } Foo();");
        fails("class A {} class B extends A {} B();");
        succeeds("class Foo {}");
        succeeds("class A { init(self, x) {} } class B extends A {} B(1);");
        fails("class A { init(self, x) {} } class B extends A {} B();");
        succeeds("class B extends A {} class A { init(self) {} } B();");
    }

    #[test]
    fn class_field_registration()
    {
        let src = concat!(
            "class Other { init(self) { self.other_field = 1; } }",
            "class Foo {",
            "    init(self, o, d) {",
            "        self.own = 1;",
            "        o.other_field = 2;",
            "        d.dict_key = 3;",
            "    }",
            "    custom_recv(me) {",
            "        me.extra = 4;",
            "    }",
            "}",
        );

        let mut input = Lexer::new(src, "src").unwrap();
        let mut prog = parse_program(&mut input).unwrap();
        prog.resolve_syms().unwrap();

        let foo = prog.classes.values().find(|c| c.name == "Foo").unwrap();
        assert!(foo.fields.contains_key("own"));
        assert!(foo.fields.contains_key("extra"));
        assert!(!foo.fields.contains_key("other_field"));
        assert!(!foo.fields.contains_key("dict_key"));
    }

    #[test]
    fn break_continue()
    {
        succeeds("loop { break; }");
        succeeds("while (true) { continue; }");
        succeeds("for (let var i = 0; i < 10; i = i + 1) { if (i == 5) break; }");
        succeeds("loop { loop { break; } break; }");
        succeeds("fun f() { loop { let g = || { loop { break; } }; break; } }");
        fails("break;");
        fails("continue;");
        fails("fun f() { break; }");
        fails("if (true) { continue; }");
        fails("loop { let f = || { break; }; }");
        fails("class Foo { m(self) { continue; } } loop { break; }");
        fails("for (break; true;) {}");
    }

    fn fails_with(src: &str, msg: &str)
    {
        dbg!(src);
        let mut input = Lexer::new(src, "src").unwrap();
        let mut prog = parse_program(&mut input).unwrap();
        let err = prog.resolve_syms().unwrap_err();
        assert_eq!(err.msg, msg);
    }

    #[test]
    fn exports()
    {
        // Exported symbols remain usable within their own unit
        succeeds("export let X = 1; export class C {} export fun f() { return X; }");

        // Importing exported functions, classes and immutable globals succeeds
        succeeds("from ./tests/import_1b import CONST_GLOBAL, Foo, ret_1; let x = CONST_GLOBAL; let y = ret_1(); let o = Foo();");
        succeeds("from ./tests/import_dag3 import SOME_CONST, f3, f4; let x = SOME_CONST + f3() + f4();");

        // Wildcard import brings in exported symbols, but not private ones
        succeeds("from ./tests/import_dag3 import *; let x = SOME_CONST + f3() + f4();");
        fails("from ./tests/import_dag3 import *; let x = PRIVATE_CONST;");
        fails("from ./tests/import_dag3 import *; let x = g3;");

        // Importing unexported declarations produces a distinct error message
        fails_with(
            "from ./tests/import_dag3 import PRIVATE_CONST;",
            "symbol `PRIVATE_CONST` is not exported by imported unit"
        );
        fails_with(
            "from ./tests/import_1b import mutable_global;",
            "symbol `mutable_global` is not exported by imported unit"
        );
        fails_with(
            "from hll import hash32;",
            "symbol `hash32` is not exported by imported unit"
        );

        // Importing a symbol that does not exist at all
        fails_with(
            "from ./tests/import_dag3 import no_such_sym;",
            "symbol `no_such_sym` not defined by imported unit"
        );
    }

    #[test]
    fn try_catch_throw()
    {
        // Catch binding is visible inside the catch block and capturable
        succeeds("try { throw 1; } catch (e) { let x = e; }");
        succeeds("try { throw 1; } catch (e) { let f = || e; }");
        succeeds("try { throw 1; } catch { let x = 2; }");

        // Catch binding is immutable
        fails("try { throw 1; } catch (e) { e = 2; }");

        // Catch binding does not leak into try or past catch
        fails("try { let x = e; } catch (e) {}");
        fails("try {} catch (e) {} let x = e;");

        // Throw resolves its operand expression
        fails("throw unknown_var;");

        // Loop control flow inside try and catch
        succeeds("loop { try { break; } catch (e) { continue; } }");
        fails("try { break; } catch (e) {}");
        fails("try {} catch (e) { continue; }");
    }

    #[test]
    fn duplicate_declarations_and_imports()
    {
        // Duplicate nested functions and local lambdas
        fails("fun outer() { fun a() {} fun a() {} }");
        fails("fun outer() { let a = || 1; let a = || 2; }");
        fails("fun outer() { let a = 1; fun a() {} }");
        fails("fun outer() { fun a() {} let a = 1; }");

        // Duplicate imports and collisions in the unit top-level scope
        fails("from math import lerp, lerp;");
        fails("from math import lerp; from math import lerp;");
        fails("from math import *; from math import *;");
        fails("from math import lerp; class lerp {}");
        fails("from math import lerp; fun lerp() {}");
        fails("from math import lerp; let lerp = 1;");
        fails("class Foo { init(self) {} } let Foo = 1;");
        fails("class Foo { init(self) {} } fun Foo() {}");

        // Wildcard imports can still be shadowed by local declarations
        succeeds("from math import *; fun lerp() {}");
        succeeds("from math import *; let lerp = 1;");
    }
}
