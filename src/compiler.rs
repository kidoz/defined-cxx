//! Semantic analysis and AST-to-bytecode lowering.
//!
//! A single pass resolves names against a stack of lexical scopes, validates
//! declarations and uses, and lowers each construct to checked bytecode. No
//! bytecode is returned if any semantic error is found. `&&` and `||` are
//! lowered to short-circuiting control flow; comparisons and logical results
//! normalize to `0`/`1`. The documented integer-literal boundary is enforced
//! here: `2147483648` is accepted only as the operand of unary `-`.

use crate::ast::{BinOp, Expr, ExprKind, Function, LValue, Program, Stmt, StmtKind, Type, UnOp};
use crate::bytecode::{
    BytecodeProgram, Function as BcFunction, Instr, LocalId, LocalKind, LocalMeta, MAX_ARRAY_LEN,
    Op,
};
use crate::diagnostic::Diagnostic;
use crate::parser::parse;
use crate::span::Span;
use std::collections::HashMap;

/// Compiles source text to a [`BytecodeProgram`] or the first [`Diagnostic`].
///
/// Runs the lexer, parser, and semantic/lowering pass without any headers
/// available (so `std::cout` is not in scope). The returned program is not yet
/// verified; callers that execute it must run [`crate::verifier`] first.
pub fn compile(source: &str) -> Result<BytecodeProgram, Diagnostic> {
    compile_with(source, false)
}

/// Like [`compile`], but `iostream` enables the `<iostream>` intrinsics
/// (`std::cout`, `std::endl`, `operator<<`) when `<iostream>` was included.
pub fn compile_with(source: &str, iostream: bool) -> Result<BytecodeProgram, Diagnostic> {
    let tokens = crate::lexer::tokenize(source)?;
    let program = parse(source, &tokens)?;
    lower_program(&program, iostream)
}

/// A function's resolved signature, shared across the lowering of all bodies.
struct FnSig {
    ret: Type,
    params: Vec<Type>,
    /// Index into the emitted [`BytecodeProgram::functions`], or `None` for a
    /// prototype that has no definition.
    code_index: Option<usize>,
    name_span: Span,
}

/// Lowers a whole translation unit: collects signatures, validates `main`, then
/// lowers each defined function body in source order.
fn lower_program(program: &Program, iostream: bool) -> Result<BytecodeProgram, Diagnostic> {
    let mut sigs: HashMap<String, FnSig> = HashMap::new();
    let mut defs: Vec<&Function> = Vec::new();

    for func in &program.functions {
        let params: Vec<Type> = func.params.iter().map(|p| p.ty).collect();
        let is_def = func.body.is_some();
        match sigs.get_mut(&func.name) {
            Some(existing) => {
                if is_def {
                    if existing.code_index.is_some() {
                        return Err(Diagnostic::semantic(
                            format!("function `{}` is already defined", func.name),
                            func.name_span,
                        ));
                    }
                    existing.code_index = Some(defs.len());
                    existing.ret = func.ret;
                    existing.params = params;
                    defs.push(func);
                }
            }
            None => {
                let code_index = if is_def {
                    let ci = defs.len();
                    defs.push(func);
                    Some(ci)
                } else {
                    None
                };
                sigs.insert(
                    func.name.clone(),
                    FnSig {
                        ret: func.ret,
                        params,
                        code_index,
                        name_span: func.name_span,
                    },
                );
            }
        }
    }

    let main = sigs
        .get("main")
        .ok_or_else(|| Diagnostic::semantic("no `int main()` function is defined", program.span))?;
    let Some(main_index) = main.code_index else {
        return Err(Diagnostic::semantic(
            "`main` is declared but never defined",
            main.name_span,
        ));
    };
    if main.ret != Type::Int {
        return Err(Diagnostic::semantic(
            "`main` must return `int`",
            main.name_span,
        ));
    }
    if !main.params.is_empty() {
        return Err(Diagnostic::semantic(
            "`main` must take no parameters",
            main.name_span,
        ));
    }

    let mut functions = Vec::with_capacity(defs.len());
    let mut strings: Vec<Vec<u8>> = Vec::new();
    for func in &defs {
        let bc = FnCompiler::new(&sigs, func.ret, &mut strings, iostream).lower_function(func)?;
        functions.push(bc);
    }
    Ok(BytecodeProgram {
        functions,
        main: main_index,
        strings,
    })
}

/// Lowers a single function body to checked bytecode.
struct FnCompiler<'a> {
    sigs: &'a HashMap<String, FnSig>,
    ret: Type,
    locals: Vec<LocalMeta>,
    /// The declared source type of each local, parallel to `locals` (used for
    /// `char` vs `int` value typing).
    local_types: Vec<Type>,
    scopes: Vec<HashMap<String, LocalId>>,
    code: Vec<Instr>,
    /// The shared program-wide string-literal pool.
    strings: &'a mut Vec<Vec<u8>>,
    /// Whether the `<iostream>` intrinsics are in scope.
    iostream: bool,
}

impl<'a> FnCompiler<'a> {
    fn new(
        sigs: &'a HashMap<String, FnSig>,
        ret: Type,
        strings: &'a mut Vec<Vec<u8>>,
        iostream: bool,
    ) -> Self {
        Self {
            sigs,
            ret,
            locals: Vec::new(),
            local_types: Vec::new(),
            scopes: Vec::new(),
            code: Vec::new(),
            strings,
            iostream,
        }
    }

    /// Interns a string literal into the shared pool, returning its index.
    fn intern_string(&mut self, bytes: &[u8]) -> usize {
        if let Some(i) = self.strings.iter().position(|s| s == bytes) {
            return i;
        }
        let i = self.strings.len();
        self.strings.push(bytes.to_vec());
        i
    }

    fn lower_function(mut self, func: &Function) -> Result<BcFunction, Diagnostic> {
        self.enter_scope();
        // Parameters are the first locals; they are initialized by the caller,
        // so they receive no `reset_local`.
        for param in &func.params {
            self.declare(param.ty, &param.name, LocalKind::Scalar, param.name_span)?;
        }
        let arity = func.params.len();

        let body = func.body.as_deref().unwrap_or(&[]);
        for stmt in body {
            self.lower_stmt(stmt)?;
        }
        self.exit_scope();

        let returns_value = self.ret != Type::Void;
        if returns_value {
            // Non-`main` value-returning functions must return on every path;
            // `main` is exempt and returns 0 on fallthrough. The trailing
            // `return 0` is a structural terminator (unreachable when the check
            // above passes).
            if func.name != "main" && !always_returns(body) {
                return Err(Diagnostic::semantic(
                    format!(
                        "control may reach the end of non-void function `{}` without returning a value",
                        func.name
                    ),
                    func.name_span,
                ));
            }
            self.emit(Op::ConstI32(0), func.span);
            self.emit(Op::Return, func.span);
        } else {
            self.emit(Op::ReturnVoid, func.span);
        }

        Ok(BcFunction {
            name: func.name.clone(),
            arity,
            returns_value,
            locals: self.locals,
            code: self.code,
        })
    }

    // --- scope and emission helpers ---

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn exit_scope(&mut self) {
        self.scopes.pop();
    }

    fn emit(&mut self, op: Op, span: Span) -> usize {
        let idx = self.code.len();
        self.code.push(Instr::new(op, span));
        idx
    }

    fn here(&self) -> usize {
        self.code.len()
    }

    /// Backpatches a jump instruction's target.
    fn patch_jump(&mut self, idx: usize, target: usize) {
        if let Some(instr) = self.code.get_mut(idx) {
            instr.op = match instr.op {
                Op::Jump(_) => Op::Jump(target),
                Op::JumpIfFalse(_) => Op::JumpIfFalse(target),
                Op::JumpIfTrue(_) => Op::JumpIfTrue(target),
                other => other,
            };
        }
    }

    /// Declares a new local of source type `ty` in the current scope, rejecting
    /// same-scope redeclaration. Returns its fresh [`LocalId`].
    fn declare(
        &mut self,
        ty: Type,
        name: &str,
        kind: LocalKind,
        span: Span,
    ) -> Result<LocalId, Diagnostic> {
        let Some(scope) = self.scopes.last_mut() else {
            return Err(Diagnostic::new(
                crate::diagnostic::Phase::Codegen,
                "internal error: no active scope during declaration",
                span,
            ));
        };
        if scope.contains_key(name) {
            return Err(Diagnostic::semantic(
                format!("`{name}` is already declared in this scope"),
                span,
            ));
        }
        let id = LocalId(self.locals.len());
        self.locals.push(LocalMeta {
            kind,
            name: name.to_string(),
        });
        self.local_types.push(ty);
        scope.insert(name.to_string(), id);
        Ok(id)
    }

    /// Resolves a name to its local id, kind, and declared source type,
    /// searching scopes innermost-first.
    fn resolve(&self, name: &str, span: Span) -> Result<(LocalId, LocalKind, Type), Diagnostic> {
        for scope in self.scopes.iter().rev() {
            if let Some(&id) = scope.get(name)
                && let Some(meta) = self.locals.get(id.0)
            {
                let ty = self.local_types.get(id.0).copied().unwrap_or(Type::Int);
                return Ok((id, meta.kind, ty));
            }
        }
        Err(Diagnostic::semantic(
            format!("use of undeclared name `{name}`"),
            span,
        ))
    }

    // --- statements ---

    fn lower_stmt(&mut self, stmt: &Stmt) -> Result<(), Diagnostic> {
        match &stmt.kind {
            StmtKind::Block(stmts) => {
                self.enter_scope();
                for s in stmts {
                    self.lower_stmt(s)?;
                }
                self.exit_scope();
                Ok(())
            }
            StmtKind::DeclScalar {
                ty,
                name,
                name_span,
                init,
            } => self.lower_decl_scalar(*ty, name, *name_span, init.as_ref()),
            StmtKind::DeclArray {
                name,
                name_span,
                len,
                len_span,
                init,
            } => self.lower_decl_array(name, *name_span, *len, *len_span, init.as_deref()),
            StmtKind::Assign { target, value } => self.lower_assign(target, value),
            StmtKind::Expr(e) => {
                let ty = self.lower_expr(e)?;
                // `int`/`char`/`ostream` expressions leave one value on the
                // stack; a `void` call leaves nothing. Discard only a value.
                if matches!(ty, Type::Int | Type::Char | Type::Ostream) {
                    self.emit(Op::Pop, e.span);
                }
                Ok(())
            }
            StmtKind::Return(value) => self.lower_return(value.as_ref(), stmt.span),
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => self.lower_if(cond, then_branch, else_branch.as_deref()),
            StmtKind::While { cond, body } => self.lower_while(cond, body),
            StmtKind::Empty => Ok(()),
        }
    }

    fn lower_decl_scalar(
        &mut self,
        ty: Type,
        name: &str,
        name_span: Span,
        init: Option<&Expr>,
    ) -> Result<(), Diagnostic> {
        let id = self.declare(ty, name, LocalKind::Scalar, name_span)?;
        // Each time control reaches the declaration, restart the lifetime.
        self.emit(Op::ResetLocal(id), name_span);
        if let Some(expr) = init {
            let init_ty = self.lower_expr(expr)?;
            self.expect_value(init_ty, expr.span)?;
            self.emit(Op::StoreScalar(id), name_span);
            // Discard the stored value pushed back by `store_scalar`.
            self.emit(Op::Pop, name_span);
        }
        Ok(())
    }

    fn lower_decl_array(
        &mut self,
        name: &str,
        name_span: Span,
        len: i64,
        len_span: Span,
        init: Option<&[Expr]>,
    ) -> Result<(), Diagnostic> {
        if len <= 0 {
            return Err(Diagnostic::semantic(
                "array length must be a positive integer",
                len_span,
            ));
        }
        if len > MAX_ARRAY_LEN {
            return Err(Diagnostic::semantic(
                format!("array length exceeds the implementation limit of {MAX_ARRAY_LEN}"),
                len_span,
            ));
        }
        let len = len as usize;
        let id = self.declare(Type::Int, name, LocalKind::Array { len }, name_span)?;
        self.emit(Op::ResetLocal(id), name_span);

        if let Some(elems) = init {
            if elems.len() > len {
                let extra = &elems[len];
                return Err(Diagnostic::semantic(
                    format!(
                        "too many array initializers: {} given for length {len}",
                        elems.len()
                    ),
                    extra.span,
                ));
            }
            // Listed elements get their values; omitted trailing elements are
            // zero-initialized. After this, every element is initialized.
            for (i, elem) in elems.iter().enumerate() {
                self.emit(Op::ConstI32(i as i32), elem.span);
                let ty = self.lower_expr(elem)?;
                self.expect_value(ty, elem.span)?;
                self.emit(Op::StoreArray(id), elem.span);
                self.emit(Op::Pop, elem.span);
            }
            for i in elems.len()..len {
                self.emit(Op::ConstI32(i as i32), name_span);
                self.emit(Op::ConstI32(0), name_span);
                self.emit(Op::StoreArray(id), name_span);
                self.emit(Op::Pop, name_span);
            }
        }
        Ok(())
    }

    fn lower_assign(&mut self, target: &LValue, value: &Expr) -> Result<(), Diagnostic> {
        match target {
            LValue::Scalar { name, span } => {
                let (id, kind, _) = self.resolve(name, *span)?;
                if let LocalKind::Array { .. } = kind {
                    return Err(Diagnostic::semantic(
                        format!("`{name}` is an array and cannot be assigned as a scalar"),
                        *span,
                    ));
                }
                let ty = self.lower_expr(value)?;
                self.expect_value(ty, value.span)?;
                self.emit(Op::StoreScalar(id), *span);
                self.emit(Op::Pop, *span);
                Ok(())
            }
            LValue::Index {
                name,
                name_span,
                index,
            } => {
                let (id, kind, _) = self.resolve(name, *name_span)?;
                if let LocalKind::Scalar = kind {
                    return Err(Diagnostic::semantic(
                        format!("`{name}` is a scalar and cannot be indexed"),
                        *name_span,
                    ));
                }
                let idx_ty = self.lower_expr(index)?;
                self.expect_value(idx_ty, index.span)?;
                let val_ty = self.lower_expr(value)?;
                self.expect_value(val_ty, value.span)?;
                self.emit(Op::StoreArray(id), *name_span);
                self.emit(Op::Pop, *name_span);
                Ok(())
            }
        }
    }

    /// Lowers `return;` or `return expr;`, checking it against the function's
    /// declared return type.
    fn lower_return(&mut self, value: Option<&Expr>, span: Span) -> Result<(), Diagnostic> {
        let returns_value = self.ret != Type::Void;
        match (returns_value, value) {
            (true, Some(e)) => {
                let ty = self.lower_expr(e)?;
                self.expect_value(ty, e.span)?;
                self.emit(Op::Return, e.span);
            }
            (true, None) => {
                return Err(Diagnostic::semantic(
                    "a non-void function must return a value",
                    span,
                ));
            }
            (false, None) => {
                self.emit(Op::ReturnVoid, span);
            }
            (false, Some(e)) => {
                return Err(Diagnostic::semantic(
                    "a `void` function cannot return a value",
                    e.span,
                ));
            }
        }
        Ok(())
    }

    fn lower_if(
        &mut self,
        cond: &Expr,
        then_branch: &Stmt,
        else_branch: Option<&Stmt>,
    ) -> Result<(), Diagnostic> {
        let ty = self.lower_expr(cond)?;
        self.expect_value(ty, cond.span)?;
        let jf = self.emit(Op::JumpIfFalse(usize::MAX), cond.span);
        self.lower_stmt(then_branch)?;
        if let Some(els) = else_branch {
            let jend = self.emit(Op::Jump(usize::MAX), cond.span);
            let else_start = self.here();
            self.patch_jump(jf, else_start);
            self.lower_stmt(els)?;
            let end = self.here();
            self.patch_jump(jend, end);
        } else {
            let end = self.here();
            self.patch_jump(jf, end);
        }
        Ok(())
    }

    fn lower_while(&mut self, cond: &Expr, body: &Stmt) -> Result<(), Diagnostic> {
        let top = self.here();
        let ty = self.lower_expr(cond)?;
        self.expect_value(ty, cond.span)?;
        let jf = self.emit(Op::JumpIfFalse(usize::MAX), cond.span);
        self.lower_stmt(body)?;
        self.emit(Op::Jump(top), cond.span);
        let end = self.here();
        self.patch_jump(jf, end);
        Ok(())
    }

    // --- expressions ---

    fn lower_expr(&mut self, expr: &Expr) -> Result<Type, Diagnostic> {
        match &expr.kind {
            ExprKind::Int(v) => {
                let value = const_i32(*v, expr.span)?;
                self.emit(Op::ConstI32(value), expr.span);
                Ok(Type::Int)
            }
            ExprKind::Char(v) => {
                self.emit(Op::ConstI32(*v), expr.span);
                Ok(Type::Char)
            }
            ExprKind::Str(_) => Err(Diagnostic::semantic(
                "string literals are only supported as `std::cout <<` operands",
                expr.span,
            )),
            ExprKind::Bool(b) => {
                self.emit(Op::ConstI32(i32::from(*b)), expr.span);
                Ok(Type::Int)
            }
            ExprKind::Var(name) => {
                let (id, kind, var_ty) = self.resolve(name, expr.span)?;
                if let LocalKind::Array { .. } = kind {
                    return Err(Diagnostic::semantic(
                        format!("`{name}` is an array and cannot be used as a scalar value"),
                        expr.span,
                    ));
                }
                self.emit(Op::LoadScalar(id), expr.span);
                // A scalar local carries its declared type (`int` or `char`).
                Ok(var_ty)
            }
            ExprKind::Index { name, index } => {
                let (id, kind, _) = self.resolve(name, expr.span)?;
                if let LocalKind::Scalar = kind {
                    return Err(Diagnostic::semantic(
                        format!("`{name}` is a scalar and cannot be indexed"),
                        expr.span,
                    ));
                }
                let idx_ty = self.lower_expr(index)?;
                self.expect_value(idx_ty, index.span)?;
                self.emit(Op::LoadArray(id), expr.span);
                Ok(Type::Int)
            }
            ExprKind::Unary { op, operand } => {
                self.lower_unary(*op, operand, expr.span)?;
                Ok(Type::Int)
            }
            ExprKind::Binary { op, lhs, rhs } => self.lower_binary(*op, lhs, rhs, expr.span),
            ExprKind::Call { name, args } => self.lower_call(name, args, expr.span),
            ExprKind::Qualified { namespace, name } => {
                self.lower_qualified(namespace, name, expr.span)
            }
        }
    }

    /// Lowers a qualified name. Only `std::cout` yields a value (the output
    /// stream); `std::endl` is handled directly by `<<`.
    fn lower_qualified(
        &mut self,
        namespace: &str,
        name: &str,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        if namespace == "std" && name == "cout" {
            if !self.iostream {
                return Err(Diagnostic::semantic(
                    "`std::cout` requires `#include <iostream>`",
                    span,
                ));
            }
            // The stream is modeled as a placeholder value carried on the stack
            // so `<<` chains can thread it.
            self.emit(Op::ConstI32(0), span);
            return Ok(Type::Ostream);
        }
        if namespace == "std" && name == "endl" {
            return Err(Diagnostic::semantic(
                "`std::endl` is only valid as a `std::cout <<` operand",
                span,
            ));
        }
        Err(Diagnostic::semantic(
            format!("unknown qualified name `{namespace}::{name}`"),
            span,
        ))
    }

    /// Lowers a function call, returning the callee's return type.
    fn lower_call(&mut self, name: &str, args: &[Expr], span: Span) -> Result<Type, Diagnostic> {
        // Copy the needed signature data out so the shared borrow ends before we
        // lower argument expressions (which borrow `self` mutably).
        let (ret, nparams, code_index) = {
            let Some(sig) = self.sigs.get(name) else {
                return Err(Diagnostic::semantic(
                    format!("call to undeclared function `{name}`"),
                    span,
                ));
            };
            (sig.ret, sig.params.len(), sig.code_index)
        };
        if args.len() != nparams {
            return Err(Diagnostic::semantic(
                format!(
                    "function `{name}` expects {nparams} argument(s), but {} were given",
                    args.len()
                ),
                span,
            ));
        }
        let Some(code_index) = code_index else {
            return Err(Diagnostic::semantic(
                format!("function `{name}` is declared but never defined"),
                span,
            ));
        };
        for arg in args {
            let ty = self.lower_expr(arg)?;
            self.expect_value(ty, arg.span)?;
        }
        self.emit(
            Op::Call {
                func: code_index,
                argc: args.len(),
            },
            span,
        );
        Ok(ret)
    }

    fn lower_unary(&mut self, op: UnOp, operand: &Expr, span: Span) -> Result<(), Diagnostic> {
        match op {
            UnOp::Pos => {
                // Identity; operand is already a valid `i32`.
                let ty = self.lower_expr(operand)?;
                self.expect_value(ty, operand.span)
            }
            UnOp::Neg => {
                // Documented boundary: `-2147483648` is the only way to spell INT_MIN.
                if let ExprKind::Int(v) = operand.kind
                    && v == -(i64::from(i32::MIN))
                {
                    self.emit(Op::ConstI32(i32::MIN), span);
                    return Ok(());
                }
                let ty = self.lower_expr(operand)?;
                self.expect_value(ty, operand.span)?;
                self.emit(Op::Neg, span);
                Ok(())
            }
            UnOp::Not => {
                // `!x` == `(x == 0)`, normalized to 0/1.
                let ty = self.lower_expr(operand)?;
                self.expect_value(ty, operand.span)?;
                self.emit(Op::ConstI32(0), span);
                self.emit(Op::Eq, span);
                Ok(())
            }
        }
    }

    fn lower_binary(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        match op {
            BinOp::And => {
                self.lower_and(lhs, rhs, span)?;
                Ok(Type::Int)
            }
            BinOp::Or => {
                self.lower_or(lhs, rhs, span)?;
                Ok(Type::Int)
            }
            BinOp::Shl => self.lower_output(lhs, rhs),
            BinOp::Mul
            | BinOp::Div
            | BinOp::Rem
            | BinOp::Add
            | BinOp::Sub
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
            | BinOp::Eq
            | BinOp::Ne => {
                let lt = self.lower_expr(lhs)?;
                self.expect_value(lt, lhs.span)?;
                let rt = self.lower_expr(rhs)?;
                self.expect_value(rt, rhs.span)?;
                let machine_op = match op {
                    BinOp::Mul => Op::Mul,
                    BinOp::Div => Op::Div,
                    BinOp::Rem => Op::Rem,
                    BinOp::Add => Op::Add,
                    BinOp::Sub => Op::Sub,
                    BinOp::Lt => Op::Lt,
                    BinOp::Le => Op::Le,
                    BinOp::Gt => Op::Gt,
                    BinOp::Ge => Op::Ge,
                    BinOp::Eq => Op::Eq,
                    // `And`/`Or`/`Shl` are handled in their own arms above; map
                    // the rest defensively without panicking.
                    _ => Op::Ne,
                };
                self.emit(machine_op, span);
                Ok(Type::Int)
            }
        }
    }

    /// Lowers `stream << value` for `std::cout`. The left operand must be the
    /// output stream (`std::cout` or a previous `<<`); the right operand is
    /// printed by type, and the stream is left on the stack for chaining.
    fn lower_output(&mut self, lhs: &Expr, rhs: &Expr) -> Result<Type, Diagnostic> {
        let lhs_ty = self.lower_expr(lhs)?;
        if lhs_ty != Type::Ostream {
            return Err(Diagnostic::semantic(
                "`<<` is only supported for `std::cout` output",
                lhs.span,
            ));
        }
        // `std::endl` and string literals are printed directly (no stack value).
        match &rhs.kind {
            ExprKind::Qualified { namespace, name } if namespace == "std" && name == "endl" => {
                self.emit(Op::ConstI32(i32::from(b'\n')), rhs.span);
                self.emit(Op::PrintChar, rhs.span);
            }
            ExprKind::Str(bytes) => {
                let idx = self.intern_string(bytes);
                self.emit(Op::PrintStr(idx), rhs.span);
            }
            _ => {
                let ty = self.lower_expr(rhs)?;
                match ty {
                    Type::Int => self.emit(Op::PrintInt, rhs.span),
                    Type::Char => self.emit(Op::PrintChar, rhs.span),
                    _ => {
                        return Err(Diagnostic::semantic(
                            "this value cannot be written with `<<`",
                            rhs.span,
                        ));
                    }
                };
            }
        }
        Ok(Type::Ostream)
    }

    /// Lowers `lhs && rhs` with short-circuit control flow, result in `{0, 1}`.
    fn lower_and(&mut self, lhs: &Expr, rhs: &Expr, span: Span) -> Result<(), Diagnostic> {
        let lt = self.lower_expr(lhs)?;
        self.expect_value(lt, lhs.span)?;
        let jf = self.emit(Op::JumpIfFalse(usize::MAX), span);
        let rt = self.lower_expr(rhs)?;
        self.expect_value(rt, rhs.span)?;
        self.emit(Op::ToBool, span);
        let jend = self.emit(Op::Jump(usize::MAX), span);
        let false_label = self.here();
        self.patch_jump(jf, false_label);
        self.emit(Op::ConstI32(0), span);
        let end = self.here();
        self.patch_jump(jend, end);
        Ok(())
    }

    /// Lowers `lhs || rhs` with short-circuit control flow, result in `{0, 1}`.
    fn lower_or(&mut self, lhs: &Expr, rhs: &Expr, span: Span) -> Result<(), Diagnostic> {
        let lt = self.lower_expr(lhs)?;
        self.expect_value(lt, lhs.span)?;
        let jt = self.emit(Op::JumpIfTrue(usize::MAX), span);
        let rt = self.lower_expr(rhs)?;
        self.expect_value(rt, rhs.span)?;
        self.emit(Op::ToBool, span);
        let jend = self.emit(Op::Jump(usize::MAX), span);
        let true_label = self.here();
        self.patch_jump(jt, true_label);
        self.emit(Op::ConstI32(1), span);
        let end = self.here();
        self.patch_jump(jend, end);
        Ok(())
    }

    /// Requires `ty` to be an integer value (`int` or `char`, which promotes to
    /// `int`); rejects `void` and `const char*` where a value is needed.
    fn expect_value(&self, ty: Type, span: Span) -> Result<(), Diagnostic> {
        match ty {
            Type::Int | Type::Char => Ok(()),
            Type::Void => Err(Diagnostic::semantic(
                "expected an integer value, but this expression has type `void`",
                span,
            )),
            Type::ConstCharPtr => Err(Diagnostic::semantic(
                "expected an integer value, but this is a string (`const char*`)",
                span,
            )),
            Type::Ostream => Err(Diagnostic::semantic(
                "expected an integer value, but this is an output stream",
                span,
            )),
        }
    }
}

/// Whether every execution path through `stmts` reaches a `return`.
///
/// Conservative: a `while` and an `if` without `else` are not considered to
/// guarantee a return. Used to require an explicit return from non-void,
/// non-`main` functions.
fn always_returns(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_always_returns)
}

fn stmt_always_returns(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Return(_) => true,
        StmtKind::Block(stmts) => always_returns(stmts),
        StmtKind::If {
            then_branch,
            else_branch: Some(els),
            ..
        } => stmt_always_returns(then_branch) && stmt_always_returns(els),
        _ => false,
    }
}

/// Validates a bare integer-literal magnitude as an `i32`.
///
/// Accepts `0..=2147483647`. The value `2147483648` is rejected here because it
/// is only legal as the operand of unary `-`, which the lowering handles before
/// calling this.
fn const_i32(v: i64, span: Span) -> Result<i32, Diagnostic> {
    i32::try_from(v).map_err(|_| {
        Diagnostic::semantic(
            "integer literal out of range; only `-2147483648` may name the minimum value",
            span,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dump(src: &str) -> String {
        compile(src).expect("compile").dump()
    }

    fn err(src: &str) -> Diagnostic {
        compile(src).expect_err("expected semantic error")
    }

    #[test]
    fn checked_ops_emitted() {
        let d = dump("int main() { return 2 + 3 * 4; }");
        assert!(d.contains("mul.checked"));
        assert!(d.contains("add.checked"));
    }

    #[test]
    fn short_circuit_and_uses_jumps() {
        let d = dump("int main() { return false && (1 / 0); }");
        assert!(d.contains("jump_if_false"));
        // The div is still compiled but guarded by the jump.
        assert!(d.contains("div.checked"));
    }

    #[test]
    fn int_min_boundary_accepted_under_neg() {
        let prog = compile("int main() { return -2147483648; }").expect("compile");
        assert!(prog.dump().contains(&format!("const {}", i32::MIN)));
    }

    #[test]
    fn bare_int_min_magnitude_rejected() {
        let d = err("int main() { return 2147483648; }");
        assert!(d.message.contains("out of range"));
    }

    #[test]
    fn undeclared_name_rejected() {
        let _ = err("int main() { return x; }");
    }

    #[test]
    fn duplicate_in_scope_rejected() {
        let _ = err("int main() { int x; int x; }");
    }

    #[test]
    fn shadowing_allowed() {
        let _ = compile("int main() { int x = 1; { int x = 2; } return x; }").expect("compile");
    }

    #[test]
    fn scalar_indexed_rejected() {
        let _ = err("int main() { int x; return x[0]; }");
    }

    #[test]
    fn array_as_scalar_rejected() {
        let _ = err("int main() { int a[2]; return a; }");
    }

    #[test]
    fn zero_length_array_rejected() {
        let _ = err("int main() { int a[0]; }");
    }

    #[test]
    fn too_many_initializers_rejected() {
        let _ = err("int main() { int a[2] = {1, 2, 3}; }");
    }

    #[test]
    fn reset_local_emitted_for_declaration() {
        let d = dump("int main() { int x = 1; return x; }");
        assert!(d.contains("reset_local"));
    }
}
