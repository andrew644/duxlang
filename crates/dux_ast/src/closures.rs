//! Where a `fn` written as a value lives. A closure has no name of its own,
//! and the rest of the compiler reads functions by name, so a `fn` literal
//! becomes a named declaration of the scope that wrote it and the literal
//! becomes `&` that name. A literal that reads a name belonging to the
//! enclosing function cannot make that journey — nothing travels with a bare
//! function address — and says so instead.

use crate::{
    Attribute, Block, Decl, Expr, FnDecl, ForKind, Ident, InterpolationPart, MatchBody, Param,
    Pattern, Program, Stmt, Type, UnaryOp,
};
use dux_source::Span;

/// A name a closure reads from the function that writes it, and where it
/// stood when it was read.
pub struct Capture {
    pub name: String,
    pub span: Span,
}

impl Program {
    /// Every `fn` literal becomes a named function of the declarations that
    /// hold it, and the literal becomes `&` that name. A literal that reads
    /// one of the enclosing function's own names is left where it is and
    /// reported. A closure written inside a closure becomes part of the
    /// function its own closure became, so the road runs until nothing more
    /// can move.
    pub fn lift_closures(&mut self) -> Vec<Capture> {
        self.lift_closures_from(0)
    }

    /// As `lift_closures`, starting the names after a number another part of
    /// the program has already used: the prelude arrives beside the entry
    /// file's declarations, and two functions may not answer to one name.
    pub fn lift_closures_from(&mut self, first: usize) -> Vec<Capture> {
        let mut lifted = Lift {
            counter: first,
            captures: Vec::new(),
        };
        loop {
            let before = lifted.counter;
            lifted.decls(&mut self.decls);
            if lifted.counter == before {
                let mut told: Vec<Capture> = Vec::new();
                for capture in lifted.captures {
                    if !told
                        .iter()
                        .any(|first| first.name == capture.name && first.span == capture.span)
                    {
                        told.push(capture);
                    }
                }
                return told;
            }
        }
    }
}

struct Lift {
    counter: usize,
    captures: Vec<Capture>,
}

impl Lift {
    fn decls(&mut self, decls: &mut Vec<Decl>) {
        let mut added: Vec<Decl> = Vec::new();
        for decl in decls.iter_mut() {
            match decl {
                Decl::Fn(function) => {
                    let mut locals = parameter_names(&function.params);
                    for statement in &mut function.body.stmts {
                        self.statement(statement, &mut locals, &mut added);
                    }
                }
                Decl::Impl(block) => {
                    for method in &mut block.methods {
                        let mut locals = parameter_names(&method.params);
                        for statement in &mut method.body.stmts {
                            self.statement(statement, &mut locals, &mut added);
                        }
                    }
                }
                Decl::Const(definition) => {
                    self.expression(&mut definition.value, &mut Vec::new(), &mut added);
                }
                Decl::Global(variable) => {
                    if let Some(value) = &mut variable.value {
                        self.expression(value, &mut Vec::new(), &mut added);
                    }
                }
                Decl::Module(namespace) => self.decls(&mut namespace.decls),
                _ => {}
            }
        }
        decls.extend(added);
    }

    fn statement(&mut self, statement: &mut Stmt, locals: &mut Vec<String>, added: &mut Vec<Decl>) {
        match statement {
            Stmt::Binding { name, value, .. } => {
                if let Some(value) = value {
                    self.expression(value, locals, added);
                }
                locals.push(name.name.clone());
            }
            Stmt::Assign { target, value, .. } => {
                self.expression(target, locals, added);
                self.expression(value, locals, added);
            }
            Stmt::Expr { expr, .. } => self.expression(expr, locals, added),
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    self.expression(value, locals, added);
                }
            }
            Stmt::Break { .. } | Stmt::Continue { .. } | Stmt::Error { .. } => {}
            Stmt::Defer { stmt, .. } => self.statement(stmt, locals, added),
            Stmt::Block { block, .. } => {
                let mut inner = locals.clone();
                self.block(block, &mut inner, added);
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let mut bound = locals.clone();
                if let Expr::CondBinding { pattern, value, .. } = cond {
                    self.expression(value, locals, added);
                    bind(pattern, &mut bound);
                } else {
                    self.expression(cond, locals, added);
                }
                self.block(then_branch, &mut bound, added);
                if let Some(else_branch) = else_branch {
                    let mut otherwise = locals.clone();
                    self.statement(else_branch, &mut otherwise, added);
                }
            }
            Stmt::Loop { body, .. } => {
                let mut inner = locals.clone();
                self.block(body, &mut inner, added);
            }
            Stmt::For { kind, body, .. } => {
                let mut inner = locals.clone();
                match kind {
                    ForKind::Condition { cond } => self.expression(cond, &mut inner, added),
                    ForKind::ThreeClause { init, cond, step } => {
                        self.statement(init, &mut inner, added);
                        self.expression(cond, &mut inner, added);
                        self.statement(step, &mut inner, added);
                    }
                    ForKind::In {
                        index,
                        value,
                        iterable,
                    } => {
                        self.expression(iterable, &mut inner, added);
                        if let Some(index) = index {
                            inner.push(index.name.clone());
                        }
                        inner.push(value.name.clone());
                    }
                }
                self.block(body, &mut inner, added);
            }
            Stmt::Match { subject, arms, .. } => {
                self.expression(subject, locals, added);
                for arm in arms {
                    let mut inner = locals.clone();
                    bind(&arm.pattern, &mut inner);
                    match &mut arm.body {
                        MatchBody::Block(block) => self.block(block, &mut inner, added),
                        MatchBody::Expr(expr) => self.expression(expr, &mut inner, added),
                        MatchBody::Stmt(stmt) => self.statement(stmt, &mut inner, added),
                    }
                    if let Some(guard) = &mut arm.guard {
                        self.expression(guard, &mut inner, added);
                    }
                }
            }
        }
    }

    fn block(&mut self, block: &mut Block, locals: &mut Vec<String>, added: &mut Vec<Decl>) {
        for statement in &mut block.stmts {
            self.statement(statement, locals, added);
        }
    }

    fn expression(&mut self, expr: &mut Expr, locals: &mut Vec<String>, added: &mut Vec<Decl>) {
        if let Expr::FnLit {
            params,
            return_ty,
            body,
            span,
        } = expr
        {
            let place = *span;
            let mut inner: Vec<String> = locals.clone();
            inner.extend(params.iter().map(|param| param.name.name.clone()));
            let mut read = Read::new(parameter_names(params));
            for statement in &mut body.stmts {
                self.statement(statement, &mut inner, added);
                self.statement_reads(statement, &mut read);
            }
            if let Some(capture) = read.captured(locals) {
                self.captures.push(capture);
                return;
            }
            self.counter += 1;
            let named = format!("closure${}", self.counter);
            let body = std::mem::take(body);
            added.push(Decl::Fn(FnDecl {
                attributes: vec![Attribute {
                    name: "no_context".to_string(),
                    arguments: Vec::new(),
                    span: place,
                }],
                private: false,
                name: Ident {
                    name: named.clone(),
                    span: place,
                },
                type_params: Vec::new(),
                params: std::mem::take(params),
                // A `fn` written where a value goes and says nothing about
                // what it answers leaves the answer for the place it lands
                // in, or for its own `return`s, to say.
                return_ty: Some(
                    std::mem::take(return_ty).unwrap_or(Type::Infer { span: place }),
                ),
                has_body: true,
                body,
                span: place,
            }));
            *expr = Expr::Unary {
                op: UnaryOp::AddressOf,
                operand: Box::new(Expr::Ident {
                    name: named,
                    span: place,
                }),
                span: place,
            };
            return;
        }
        match expr {
            Expr::Int { .. }
            | Expr::Float { .. }
            | Expr::Str { .. }
            | Expr::Char { .. }
            | Expr::Bool { .. }
            | Expr::Ident { .. }
            | Expr::Path { .. }
            | Expr::Held { .. }
            | Expr::TypeLit { .. }
            | Expr::Error { .. } => {}
            Expr::Call { callee, args, .. } => {
                self.expression(callee, locals, added);
                for arg in args {
                    self.expression(arg, locals, added);
                }
            }
            Expr::Field { base, .. } => self.expression(base, locals, added),
            Expr::Index { base, index, .. } => {
                self.expression(base, locals, added);
                self.expression(index, locals, added);
            }
            Expr::Range { start, end, .. } => {
                if let Some(start) = start {
                    self.expression(start, locals, added);
                }
                if let Some(end) = end {
                    self.expression(end, locals, added);
                }
            }
            Expr::Member { base, .. } => self.expression(base, locals, added),
            Expr::Tuple { elements, .. } | Expr::ArrayLiteral { elements, .. } => {
                for element in elements {
                    self.expression(element, locals, added);
                }
            }
            Expr::RepeatedArray { value, len, .. } => {
                self.expression(value, locals, added);
                self.expression(len, locals, added);
            }
            Expr::StructLiteral { fields, .. } => {
                for (_, value) in fields {
                    self.expression(value, locals, added);
                }
            }
            Expr::CondBinding { value, .. } => self.expression(value, locals, added),
            Expr::Match { subject, arms, .. } => {
                self.expression(subject, locals, added);
                for arm in arms {
                    match &mut arm.body {
                        MatchBody::Block(block) => self.block(block, locals, added),
                        MatchBody::Expr(expr) => self.expression(expr, locals, added),
                        MatchBody::Stmt(stmt) => self.statement(stmt, locals, added),
                    }
                    if let Some(guard) = &mut arm.guard {
                        self.expression(guard, locals, added);
                    }
                }
            }
            Expr::InterpString { parts, .. } => {
                for part in parts {
                    if let InterpolationPart::Hole {
                        written: Some(value),
                        ..
                    } = part
                    {
                        self.expression(value, locals, added);
                    }
                }
            }
            Expr::NamedArg { value, .. } => self.expression(value, locals, added),
            Expr::If {
                cond,
                then_arm,
                else_arm,
                ..
            } => {
                self.expression(cond, locals, added);
                self.expression(then_arm, locals, added);
                if let Some(else_arm) = else_arm {
                    self.expression(else_arm, locals, added);
                }
            }
            Expr::Block { block, value, .. } => {
                for statement in &mut block.stmts {
                    self.statement(statement, locals, added);
                }
                self.expression(value, locals, added);
            }
            Expr::Unary { operand, .. } => self.expression(operand, locals, added),
            Expr::Binary { lhs, rhs, .. } => {
                self.expression(lhs, locals, added);
                self.expression(rhs, locals, added);
            }
            Expr::Cast { value, .. } => self.expression(value, locals, added),
            Expr::Try { operand, .. } => self.expression(operand, locals, added),
            Expr::Chain { source, rest, .. } => {
                self.expression(source, locals, added);
                self.expression(rest, locals, added);
            }
            Expr::Coalesce {
                held, otherwise, ..
            } => {
                self.expression(held, locals, added);
                self.expression(otherwise, locals, added);
            }
            Expr::Paren { inner, .. } => self.expression(inner, locals, added),
            Expr::FnLit { .. } => {}
        }
    }

    /// The names a closure body reads that it does not own: every walk stops
    /// at the first reading of one that was bound outside, which is the one
    /// to show.
    fn statement_reads(&self, statement: &mut Stmt, read: &mut Read) {
        match statement {
            Stmt::Binding { name, value, .. } => {
                if let Some(value) = value {
                    self.expression_reads(value, read);
                }
                read.bound.push(name.name.clone());
            }
            Stmt::Assign { target, value, .. } => {
                self.expression_reads(target, read);
                self.expression_reads(value, read);
            }
            Stmt::Expr { expr, .. } => self.expression_reads(expr, read),
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    self.expression_reads(value, read);
                }
            }
            Stmt::Break { .. } | Stmt::Continue { .. } | Stmt::Error { .. } => {}
            Stmt::Defer { stmt, .. } => self.statement_reads(stmt, read),
            Stmt::Block { block, .. } => {
                for statement in &mut block.stmts {
                    self.statement_reads(statement, read);
                }
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                if let Expr::CondBinding { pattern, value, .. } = cond {
                    self.expression_reads(value, read);
                    bind(pattern, &mut read.bound);
                } else {
                    self.expression_reads(cond, read);
                }
                for statement in &mut then_branch.stmts {
                    self.statement_reads(statement, read);
                }
                if let Some(else_branch) = else_branch {
                    self.statement_reads(else_branch, read);
                }
            }
            Stmt::Loop { body, .. } => {
                for statement in &mut body.stmts {
                    self.statement_reads(statement, read);
                }
            }
            Stmt::For { kind, body, .. } => {
                match kind {
                    ForKind::Condition { cond } => self.expression_reads(cond, read),
                    ForKind::ThreeClause { init, cond, step } => {
                        self.statement_reads(init, read);
                        self.expression_reads(cond, read);
                        self.statement_reads(step, read);
                    }
                    ForKind::In {
                        index,
                        value,
                        iterable,
                    } => {
                        self.expression_reads(iterable, read);
                        if let Some(index) = index {
                            read.bound.push(index.name.clone());
                        }
                        read.bound.push(value.name.clone());
                    }
                }
                for statement in &mut body.stmts {
                    self.statement_reads(statement, read);
                }
            }
            Stmt::Match { subject, arms, .. } => {
                self.expression_reads(subject, read);
                for arm in arms {
                    bind(&arm.pattern, &mut read.bound);
                    if let Some(guard) = &mut arm.guard {
                        self.expression_reads(guard, read);
                    }
                    match &mut arm.body {
                        MatchBody::Block(block) => {
                            for statement in &mut block.stmts {
                                self.statement_reads(statement, read);
                            }
                        }
                        MatchBody::Expr(expr) => self.expression_reads(expr, read),
                        MatchBody::Stmt(stmt) => self.statement_reads(stmt, read),
                    }
                }
            }
        }
    }

    fn expression_reads(&self, expr: &mut Expr, read: &mut Read) {
        match expr {
            Expr::Ident { name, span } => {
                if !read.bound.iter().any(|bound| bound == name) {
                    read.read.push((name.clone(), *span));
                }
            }
            Expr::Call { callee, args, .. } => {
                self.expression_reads(callee, read);
                for arg in args {
                    self.expression_reads(arg, read);
                }
            }
            Expr::Field { base, .. } => self.expression_reads(base, read),
            Expr::Index { base, index, .. } => {
                self.expression_reads(base, read);
                self.expression_reads(index, read);
            }
            Expr::Range { start, end, .. } => {
                if let Some(start) = start {
                    self.expression_reads(start, read);
                }
                if let Some(end) = end {
                    self.expression_reads(end, read);
                }
            }
            Expr::Member { base, .. } => self.expression_reads(base, read),
            Expr::Tuple { elements, .. } | Expr::ArrayLiteral { elements, .. } => {
                for element in elements {
                    self.expression_reads(element, read);
                }
            }
            Expr::RepeatedArray { value, len, .. } => {
                self.expression_reads(value, read);
                self.expression_reads(len, read);
            }
            Expr::StructLiteral { fields, .. } => {
                for (_, value) in fields {
                    self.expression_reads(value, read);
                }
            }
            Expr::CondBinding { value, .. } => self.expression_reads(value, read),
            Expr::Match { subject, arms, .. } => {
                self.expression_reads(subject, read);
                for arm in arms {
                    bind(&arm.pattern, &mut read.bound);
                    if let Some(guard) = &mut arm.guard {
                        self.expression_reads(guard, read);
                    }
                    match &mut arm.body {
                        MatchBody::Block(block) => {
                            for statement in &mut block.stmts {
                                self.statement_reads(statement, read);
                            }
                        }
                        MatchBody::Expr(expr) => self.expression_reads(expr, read),
                        MatchBody::Stmt(stmt) => self.statement_reads(stmt, read),
                    }
                }
            }
            Expr::InterpString { parts, .. } => {
                for part in parts {
                    if let InterpolationPart::Hole {
                        written: Some(value),
                        ..
                    } = part
                    {
                        self.expression_reads(value, read);
                    }
                }
            }
            Expr::NamedArg { value, .. } => self.expression_reads(value, read),
            Expr::If {
                cond,
                then_arm,
                else_arm,
                ..
            } => {
                self.expression_reads(cond, read);
                self.expression_reads(then_arm, read);
                if let Some(else_arm) = else_arm {
                    self.expression_reads(else_arm, read);
                }
            }
            Expr::Block { block, value, .. } => {
                for statement in &mut block.stmts {
                    self.statement_reads(statement, read);
                }
                self.expression_reads(value, read);
            }
            Expr::Unary { operand, .. } => self.expression_reads(operand, read),
            Expr::Binary { lhs, rhs, .. } => {
                self.expression_reads(lhs, read);
                self.expression_reads(rhs, read);
            }
            Expr::Cast { value, .. } => self.expression_reads(value, read),
            Expr::Try { operand, .. } => self.expression_reads(operand, read),
            Expr::Chain { source, rest, .. } => {
                self.expression_reads(source, read);
                self.expression_reads(rest, read);
            }
            Expr::Coalesce {
                held, otherwise, ..
            } => {
                self.expression_reads(held, read);
                self.expression_reads(otherwise, read);
            }
            Expr::Paren { inner, .. } => self.expression_reads(inner, read),
            Expr::FnLit { params, body, .. } => {
                read.bound
                    .extend(params.iter().map(|p| p.name.name.clone()));
                for statement in &mut body.stmts {
                    self.statement_reads(statement, read);
                }
            }
            _ => {}
        }
    }
}

/// What a closure body reads and what it binds: a name it binds is its own,
/// and a name it only reads may belong to someone else.
struct Read {
    bound: Vec<String>,
    read: Vec<(String, Span)>,
}

impl Read {
    fn new(bound: Vec<String>) -> Self {
        Self {
            bound,
            read: Vec::new(),
        }
    }

    /// The first name the body reads that the enclosing function bound.
    fn captured(&self, locals: &[String]) -> Option<Capture> {
        for (name, span) in &self.read {
            if locals.iter().any(|local| local == name) {
                return Some(Capture {
                    name: name.clone(),
                    span: *span,
                });
            }
        }
        None
    }
}

fn parameter_names(params: &[Param]) -> Vec<String> {
    params.iter().map(|param| param.name.name.clone()).collect()
}

/// The names a pattern binds, which the arm reading it owns from here on.
fn bind(pattern: &Pattern, bound: &mut Vec<String>) {
    bound.extend(pattern.binders().iter().map(|name| name.name.clone()));
}
