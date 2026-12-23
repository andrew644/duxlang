//! What a name written through a package word reaches, seen from the file that
//! wrote it.
//!
//! A file says `book.total()` because it wrote `import ledger as book`; the
//! program files that name under `ledger`, which is what the declaration is
//! called by everywhere else. Settling rewrites the first spelling into the
//! second, and says where a file reached for a package it never imported.

use crate::imports::Imports;
use crate::{
    Block, Decl, Expr, FieldPattern, ForKind, ImplDecl, InterpolationPart, MatchArm, MatchBody,
    Pattern, Program, Stmt, StructDecl, TraitDecl, Type, VariantBody,
};
use dux_diag::{code, Diagnostic};
use dux_source::Span;

impl Program {
    /// Settle every name the program says through a package word to the package
    /// the writing file reached, and refuse the file that says a package word it
    /// never wrote.
    ///
    /// `bases` comes from the resolver: the `word.member` names whose `word` is
    /// a package rather than a value the file bound, which only a walk that
    /// knows what is bound where can tell.
    pub fn settle_qualifiers(
        &mut self,
        imports: &Imports,
        bases: &[(Span, String)],
    ) -> Vec<Diagnostic> {
        let mut settling = Settling {
            imports,
            bases,
            diagnostics: Vec::new(),
        };
        settling.decls(&mut self.decls);
        settling.diagnostics
    }
}

struct Settling<'a> {
    imports: &'a Imports,
    bases: &'a [(Span, String)],
    diagnostics: Vec<Diagnostic>,
}

impl Settling<'_> {
    fn decls(&mut self, decls: &mut Vec<Decl>) {
        for decl in decls {
            self.decl(decl);
        }
    }

    fn decl(&mut self, decl: &mut Decl) {
        match decl {
            Decl::Fn(function) => self.function(function),
            Decl::Struct(record) => self.record(record),
            Decl::Enum(sum) => {
                for variant in &mut sum.variants {
                    match &mut variant.body {
                        VariantBody::Empty => {}
                        VariantBody::Tuple(types) => {
                            for ty in types {
                                self.ty(ty);
                            }
                        }
                        VariantBody::Named(fields) => {
                            for field in fields {
                                self.ty(&mut field.ty);
                                if let Some(default) = &mut field.default {
                                    self.expression(default);
                                }
                            }
                        }
                    }
                }
            }
            Decl::Const(value) => {
                if let Some(ty) = &mut value.ty {
                    self.ty(ty);
                }
                self.expression(&mut value.value);
            }
            Decl::Global(value) => {
                if let Some(ty) = &mut value.ty {
                    self.ty(ty);
                }
                if let Some(value) = &mut value.value {
                    self.expression(value);
                }
            }
            Decl::TypeAlias(alias) => self.ty(&mut alias.aliased),
            Decl::Trait(trait_) => self.trait_(trait_),
            Decl::Impl(impl_block) => self.impl_(impl_block),
            Decl::Namespace(namespace) => self.decls(&mut namespace.decls),
            Decl::Extern(extern_block) => {
                for function in &mut extern_block.functions {
                    self.function(function);
                }
            }
            Decl::Error { .. } => {}
        }
    }

    fn function(&mut self, function: &mut crate::FnDecl) {
        for parameter in &mut function.params {
            self.ty(&mut parameter.ty);
            if let Some(default) = &mut parameter.default {
                self.expression(default);
            }
        }
        if let Some(return_ty) = &mut function.return_ty {
            self.ty(return_ty);
        }
        self.block(&mut function.body);
    }

    fn record(&mut self, record: &mut StructDecl) {
        for field in &mut record.fields {
            self.ty(&mut field.ty);
            if let Some(default) = &mut field.default {
                self.expression(default);
            }
        }
    }

    fn trait_(&mut self, trait_: &mut TraitDecl) {
        for method in &mut trait_.methods {
            self.function(method);
        }
    }

    fn impl_(&mut self, impl_block: &mut ImplDecl) {
        for ty in impl_block
            .trait_args
            .iter_mut()
            .chain(impl_block.type_args.iter_mut())
        {
            self.ty(ty);
        }
        for method in &mut impl_block.methods {
            self.function(method);
        }
    }

    fn block(&mut self, block: &mut Block) {
        for statement in &mut block.stmts {
            self.statement(statement);
        }
    }

    fn statement(&mut self, statement: &mut Stmt) {
        match statement {
            Stmt::Binding { ty, value, .. } => {
                if let Some(ty) = ty {
                    self.ty(ty);
                }
                if let Some(value) = value {
                    self.expression(value);
                }
            }
            Stmt::Assign { target, value, .. } => {
                self.expression(target);
                self.expression(value);
            }
            Stmt::Expr { expr, .. } => self.expression(expr),
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    self.expression(value);
                }
            }
            Stmt::Defer { stmt, .. } => self.statement(stmt),
            Stmt::Block { block, .. } => self.block(block),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.pattern_condition(cond);
                self.block(then_branch);
                if let Some(else_branch) = else_branch {
                    self.statement(else_branch);
                }
            }
            Stmt::Loop { body, .. } => self.block(body),
            Stmt::For { kind, body, .. } => {
                match kind {
                    ForKind::Condition { cond } => self.pattern_condition(cond),
                    ForKind::ThreeClause { init, cond, step } => {
                        self.statement(init);
                        self.pattern_condition(cond);
                        self.statement(step);
                    }
                    ForKind::In { iterable, .. } => self.expression(iterable),
                }
                self.block(body);
            }
            Stmt::Match { subject, arms, .. } => {
                self.expression(subject);
                for arm in arms {
                    self.arm(arm);
                }
            }
            Stmt::Break { .. } | Stmt::Continue { .. } | Stmt::Error { .. } => {}
        }
    }

    /// A loop's or branch's head is a condition or a pattern matched against a
    /// value; either way the value is an expression and a pattern may stand in
    /// front of it.
    fn pattern_condition(&mut self, cond: &mut Expr) {
        if let Expr::CondBinding { pattern, value, .. } = cond {
            self.pattern(pattern);
            self.expression(value);
            return;
        }
        self.expression(cond);
    }

    fn arm(&mut self, arm: &mut MatchArm) {
        self.pattern(&mut arm.pattern);
        if let Some(guard) = &mut arm.guard {
            self.expression(guard);
        }
        match &mut arm.body {
            MatchBody::Expr(expr) => self.expression(expr),
            MatchBody::Block(block) => self.block(block),
            MatchBody::Stmt(stmt) => self.statement(stmt),
        }
    }

    fn pattern(&mut self, pattern: &mut Pattern) {
        match pattern {
            Pattern::Literal { value, .. } => self.expression(value),
            Pattern::Path {
                qualifier, span, ..
            } => {
                let mut spelled = qualifier.clone();
                self.text(*span, &mut spelled);
                *qualifier = spelled;
            }
            Pattern::Tuple {
                qualifier,
                elements,
                span,
                ..
            } => {
                if let Some(qualifier) = qualifier {
                    let mut spelled = qualifier.clone();
                    self.text(*span, &mut spelled);
                    *qualifier = spelled;
                }
                for element in elements {
                    self.pattern(element);
                }
            }
            Pattern::Struct {
                qualifier,
                fields,
                span,
                ..
            } => {
                if let Some(qualifier) = qualifier {
                    let mut spelled = qualifier.clone();
                    self.text(*span, &mut spelled);
                    *qualifier = spelled;
                }
                for field in fields {
                    if let FieldPattern::Nested { pattern, .. } = field {
                        self.pattern(pattern);
                    }
                }
            }
            Pattern::Range { start, end, .. } => {
                self.pattern(start);
                self.pattern(end);
            }
            Pattern::Or { alternatives, .. } => {
                for alternative in alternatives {
                    self.pattern(alternative);
                }
            }
            Pattern::Wildcard { .. }
            | Pattern::Else { .. }
            | Pattern::Name { .. }
            | Pattern::Error { .. } => {}
        }
    }

    fn ty(&mut self, ty: &mut Type) {
        match ty {
            Type::Named { name, args, span } => {
                let mut spelled = name.clone();
                self.text(*span, &mut spelled);
                *name = spelled;
                for arg in args {
                    self.ty(arg);
                }
            }
            Type::Pointer { pointee, .. }
            | Type::Slice {
                element: pointee, ..
            } => self.ty(pointee),
            Type::Array { element, len, .. } => {
                self.ty(element);
                self.expression(len);
            }
            Type::Tuple { elements, .. } => {
                for element in elements {
                    self.ty(element);
                }
            }
            Type::Function {
                params, return_ty, ..
            } => {
                for param in params {
                    self.ty(param);
                }
                if let Some(return_ty) = return_ty {
                    self.ty(return_ty);
                }
            }
            Type::ConstArgument { value, .. } => self.expression(value),
            Type::ImplTrait { .. } | Type::Infer { .. } | Type::Error { .. } => {}
        }
    }

    fn expression(&mut self, expr: &mut Expr) {
        if let Expr::Field { base, name, .. } = expr {
            let settled = self.settled_base(base);
            if let Some(filed_under) = settled {
                if filed_under.is_empty() {
                    // The file said its own package; its names are not filed
                    // under a word, so what stands after the dot is the name.
                    *expr = Expr::Ident {
                        name: name.name.clone(),
                        span: name.span,
                    };
                    return;
                }
                if let Expr::Ident { name: holder, .. } = base.as_mut() {
                    *holder = filed_under;
                }
            }
        }
        match expr {
            Expr::Ident { name, span } => {
                if name.contains('.') {
                    let mut spelled = name.clone();
                    self.text(*span, &mut spelled);
                    *name = spelled;
                }
            }
            Expr::Call { callee, args, .. } => {
                self.expression(callee);
                for arg in args {
                    self.expression(arg);
                }
            }
            Expr::Field { base, .. } => self.expression(base),
            Expr::Index { base, index, .. } => {
                self.expression(base);
                self.expression(index);
            }
            Expr::Range { start, end, .. } => {
                if let Some(start) = start {
                    self.expression(start);
                }
                if let Some(end) = end {
                    self.expression(end);
                }
            }
            Expr::Member { base, .. } => self.expression(base),
            Expr::Tuple { elements, .. } | Expr::ArrayLiteral { elements, .. } => {
                for element in elements {
                    self.expression(element);
                }
            }
            Expr::RepeatedArray { value, len, .. } => {
                self.expression(value);
                self.expression(len);
            }
            Expr::Path {
                qualifier,
                args,
                span,
                ..
            } => {
                let span = *span;
                let mut spelled = qualifier.clone();
                if !spelled.is_empty() {
                    self.text(span, &mut spelled);
                }
                *qualifier = spelled;
                for arg in args {
                    self.ty(arg);
                }
            }
            Expr::StructLiteral { name, span, .. } => {
                let at = *span;
                self.text(at, name);
            }
            Expr::CondBinding { pattern, value, .. } => {
                self.pattern(pattern);
                self.expression(value);
            }
            Expr::Match { subject, arms, .. } => {
                self.expression(subject);
                for arm in arms {
                    self.arm(arm);
                }
            }
            Expr::InterpString { parts, .. } => {
                for part in parts {
                    if let InterpolationPart::Hole {
                        written: Some(value),
                        ..
                    } = part
                    {
                        self.expression(value);
                    }
                }
            }
            Expr::NamedArg { value, .. } => self.expression(value),
            Expr::If {
                cond,
                then_arm,
                else_arm,
                ..
            } => {
                self.pattern_condition(cond);
                self.expression(then_arm);
                if let Some(else_arm) = else_arm {
                    self.expression(else_arm);
                }
            }
            Expr::Block { block, value, .. } => {
                self.block(block);
                self.expression(value);
            }
            Expr::Unary { operand, .. } | Expr::Try { operand, .. } => self.expression(operand),
            Expr::Chain { source, rest, .. } => {
                self.expression(source);
                self.expression(rest);
            }
            Expr::Coalesce {
                held, otherwise, ..
            } => {
                self.expression(held);
                self.expression(otherwise);
            }
            Expr::Binary { lhs, rhs, .. } => {
                self.expression(lhs);
                self.expression(rhs);
            }
            Expr::Cast { value, .. } => self.expression(value),
            Expr::Paren { inner, .. } => self.expression(inner),
            Expr::TypeLit { ty, .. } => self.ty(ty),
            Expr::FnLit {
                params,
                return_ty,
                body,
                ..
            } => {
                for parameter in params {
                    self.ty(&mut parameter.ty);
                }
                if let Some(return_ty) = return_ty {
                    self.ty(return_ty);
                }
                self.block(body);
            }
            Expr::Int { .. }
            | Expr::Float { .. }
            | Expr::Str { .. }
            | Expr::Char { .. }
            | Expr::Bool { .. }
            | Expr::Held { .. }
            | Expr::Error { .. } => {}
        }
    }

    /// The base of a `word.member` the resolver settled to a package word.
    fn settled_base(&self, base: &mut Box<Expr>) -> Option<String> {
        let Expr::Ident { span, .. } = base.as_ref() else {
            return None;
        };
        self.bases
            .iter()
            .find(|(at, _)| at == span)
            .map(|(_, filed_under)| filed_under.clone())
    }

    /// Settle the word a name starts with. `text` is the whole name as written,
    /// `word.rest` or `word.rest::more`; a name with no dot is not reaching
    /// through a package and is left alone.
    fn text(&mut self, at: Span, text: &mut String) {
        let Some(dot) = text.find('.') else {
            return;
        };
        let (word, rest) = text.split_at(dot);
        let (word, rest) = (word.to_string(), rest[1..].to_string());
        let Some(filed_under) = self.reach(at, &word) else {
            return;
        };
        *text = if filed_under.is_empty() {
            rest
        } else {
            format!("{filed_under}.{rest}")
        };
    }

    /// Where the file at `at` reaches `word` as a package: the word it is filed
    /// under, or nothing when the word means what it already says. A word that
    /// names a package of this build in a file that never imported it is said
    /// there, because nothing else will.
    fn reach(&mut self, at: Span, word: &str) -> Option<String> {
        if let Some(filed_under) = self.imports.settled(at, word) {
            return Some(filed_under);
        }
        if self.imports.speaks(at) && !self.imports.reaches(at, word) {
            if let Some(package) = self.imports.name_of(word) {
                self.diagnostics.push(
                    Diagnostic::error(
                        code::UNDECLARED,
                        format!("`{word}` is a package this file did not import"),
                    )
                    .with_span(at)
                    .with_label("this file never wrote that import")
                    .with_help(format!("write `import {package}` to reach it from here")),
                );
            }
        }
        None
    }
}
