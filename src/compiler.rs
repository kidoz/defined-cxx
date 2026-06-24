//! Semantic analysis and AST-to-bytecode lowering.
//!
//! A single pass resolves names against a stack of lexical scopes, validates
//! declarations and uses, and lowers each construct to checked bytecode. No
//! bytecode is returned if any semantic error is found. `&&` and `||` are
//! lowered to short-circuiting control flow; comparisons and logical results
//! normalize to `0`/`1`. The documented integer-literal boundary is enforced
//! here: `2147483648` is accepted only as the operand of unary `-`.

use crate::ast::{BinOp, Expr, ExprKind, LValue, Program, Stmt, StmtKind, UnOp};
use crate::bytecode::{BytecodeProgram, Instr, LocalId, LocalKind, LocalMeta, MAX_ARRAY_LEN, Op};
use crate::diagnostic::Diagnostic;
use crate::parser::parse;
use crate::span::Span;
use std::collections::HashMap;

/// Compiles source text to a [`BytecodeProgram`] or the first [`Diagnostic`].
///
/// Runs the lexer, parser, and semantic/lowering pass. The returned program is
/// not yet verified; callers that execute it must run [`crate::verifier`] first.
pub fn compile(source: &str) -> Result<BytecodeProgram, Diagnostic> {
    let tokens = crate::lexer::tokenize(source)?;
    let program = parse(source, &tokens)?;
    Compiler::new().lower_program(&program)
}

struct Compiler {
    locals: Vec<LocalMeta>,
    scopes: Vec<HashMap<String, LocalId>>,
    code: Vec<Instr>,
}

impl Compiler {
    fn new() -> Self {
        Self {
            locals: Vec::new(),
            scopes: Vec::new(),
            code: Vec::new(),
        }
    }

    fn lower_program(mut self, program: &Program) -> Result<BytecodeProgram, Diagnostic> {
        self.enter_scope();
        for stmt in &program.body {
            self.lower_stmt(stmt)?;
        }
        self.exit_scope();
        // Implicit `return 0` for falling off the end of `main`. This also
        // guarantees the instruction stream ends with a return.
        self.emit(Op::ConstI32(0), program.span);
        self.emit(Op::Return, program.span);
        Ok(BytecodeProgram {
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

    /// Declares a new local in the current scope, rejecting same-scope
    /// redeclaration. Returns its fresh [`LocalId`].
    fn declare(&mut self, name: &str, kind: LocalKind, span: Span) -> Result<LocalId, Diagnostic> {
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
        scope.insert(name.to_string(), id);
        Ok(id)
    }

    /// Resolves a name to its local, searching scopes innermost-first.
    fn resolve(&self, name: &str, span: Span) -> Result<(LocalId, LocalKind), Diagnostic> {
        for scope in self.scopes.iter().rev() {
            if let Some(&id) = scope.get(name)
                && let Some(meta) = self.locals.get(id.0)
            {
                return Ok((id, meta.kind));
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
                name,
                name_span,
                init,
            } => self.lower_decl_scalar(name, *name_span, init.as_ref()),
            StmtKind::DeclArray {
                name,
                name_span,
                len,
                len_span,
                init,
            } => self.lower_decl_array(name, *name_span, *len, *len_span, init.as_deref()),
            StmtKind::Assign { target, value } => self.lower_assign(target, value),
            StmtKind::Expr(e) => {
                self.lower_expr(e)?;
                self.emit(Op::Pop, e.span);
                Ok(())
            }
            StmtKind::Return(e) => {
                self.lower_expr(e)?;
                self.emit(Op::Return, e.span);
                Ok(())
            }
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
        name: &str,
        name_span: Span,
        init: Option<&Expr>,
    ) -> Result<(), Diagnostic> {
        let id = self.declare(name, LocalKind::Scalar, name_span)?;
        // Each time control reaches the declaration, restart the lifetime.
        self.emit(Op::ResetLocal(id), name_span);
        if let Some(expr) = init {
            self.lower_expr(expr)?;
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
        let id = self.declare(name, LocalKind::Array { len }, name_span)?;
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
                self.lower_expr(elem)?;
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
                let (id, kind) = self.resolve(name, *span)?;
                if let LocalKind::Array { .. } = kind {
                    return Err(Diagnostic::semantic(
                        format!("`{name}` is an array and cannot be assigned as a scalar"),
                        *span,
                    ));
                }
                self.lower_expr(value)?;
                self.emit(Op::StoreScalar(id), *span);
                self.emit(Op::Pop, *span);
                Ok(())
            }
            LValue::Index {
                name,
                name_span,
                index,
            } => {
                let (id, kind) = self.resolve(name, *name_span)?;
                if let LocalKind::Scalar = kind {
                    return Err(Diagnostic::semantic(
                        format!("`{name}` is a scalar and cannot be indexed"),
                        *name_span,
                    ));
                }
                self.lower_expr(index)?;
                self.lower_expr(value)?;
                self.emit(Op::StoreArray(id), *name_span);
                self.emit(Op::Pop, *name_span);
                Ok(())
            }
        }
    }

    fn lower_if(
        &mut self,
        cond: &Expr,
        then_branch: &Stmt,
        else_branch: Option<&Stmt>,
    ) -> Result<(), Diagnostic> {
        self.lower_expr(cond)?;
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
        self.lower_expr(cond)?;
        let jf = self.emit(Op::JumpIfFalse(usize::MAX), cond.span);
        self.lower_stmt(body)?;
        self.emit(Op::Jump(top), cond.span);
        let end = self.here();
        self.patch_jump(jf, end);
        Ok(())
    }

    // --- expressions ---

    fn lower_expr(&mut self, expr: &Expr) -> Result<(), Diagnostic> {
        match &expr.kind {
            ExprKind::Int(v) => {
                let value = const_i32(*v, expr.span)?;
                self.emit(Op::ConstI32(value), expr.span);
                Ok(())
            }
            ExprKind::Bool(b) => {
                self.emit(Op::ConstI32(i32::from(*b)), expr.span);
                Ok(())
            }
            ExprKind::Var(name) => {
                let (id, kind) = self.resolve(name, expr.span)?;
                if let LocalKind::Array { .. } = kind {
                    return Err(Diagnostic::semantic(
                        format!("`{name}` is an array and cannot be used as a scalar value"),
                        expr.span,
                    ));
                }
                self.emit(Op::LoadScalar(id), expr.span);
                Ok(())
            }
            ExprKind::Index { name, index } => {
                let (id, kind) = self.resolve(name, expr.span)?;
                if let LocalKind::Scalar = kind {
                    return Err(Diagnostic::semantic(
                        format!("`{name}` is a scalar and cannot be indexed"),
                        expr.span,
                    ));
                }
                self.lower_expr(index)?;
                self.emit(Op::LoadArray(id), expr.span);
                Ok(())
            }
            ExprKind::Unary { op, operand } => self.lower_unary(*op, operand, expr.span),
            ExprKind::Binary { op, lhs, rhs } => self.lower_binary(*op, lhs, rhs, expr.span),
        }
    }

    fn lower_unary(&mut self, op: UnOp, operand: &Expr, span: Span) -> Result<(), Diagnostic> {
        match op {
            UnOp::Pos => {
                // Identity; operand is already a valid `i32`.
                self.lower_expr(operand)
            }
            UnOp::Neg => {
                // Documented boundary: `-2147483648` is the only way to spell INT_MIN.
                if let ExprKind::Int(v) = operand.kind
                    && v == -(i64::from(i32::MIN))
                {
                    self.emit(Op::ConstI32(i32::MIN), span);
                    return Ok(());
                }
                self.lower_expr(operand)?;
                self.emit(Op::Neg, span);
                Ok(())
            }
            UnOp::Not => {
                // `!x` == `(x == 0)`, normalized to 0/1.
                self.lower_expr(operand)?;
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
    ) -> Result<(), Diagnostic> {
        match op {
            BinOp::And => self.lower_and(lhs, rhs, span),
            BinOp::Or => self.lower_or(lhs, rhs, span),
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
                self.lower_expr(lhs)?;
                self.lower_expr(rhs)?;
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
                    // `And`/`Or` are short-circuited in their own arms above;
                    // map them defensively without panicking.
                    _ => Op::Ne,
                };
                self.emit(machine_op, span);
                Ok(())
            }
        }
    }

    /// Lowers `lhs && rhs` with short-circuit control flow, result in `{0, 1}`.
    fn lower_and(&mut self, lhs: &Expr, rhs: &Expr, span: Span) -> Result<(), Diagnostic> {
        self.lower_expr(lhs)?;
        let jf = self.emit(Op::JumpIfFalse(usize::MAX), span);
        self.lower_expr(rhs)?;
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
        self.lower_expr(lhs)?;
        let jt = self.emit(Op::JumpIfTrue(usize::MAX), span);
        self.lower_expr(rhs)?;
        self.emit(Op::ToBool, span);
        let jend = self.emit(Op::Jump(usize::MAX), span);
        let true_label = self.here();
        self.patch_jump(jt, true_label);
        self.emit(Op::ConstI32(1), span);
        let end = self.here();
        self.patch_jump(jend, end);
        Ok(())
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
