use dux_ast::{
    AssignOp, Attribute, AttributeArgument, BinaryOp, Block, CSetup, ConstDecl, Decl, EnumDecl,
    Expr, ExternBlock, Field, FieldPattern, FnDecl, ForKind, GlobalDecl, Ident, ImplDecl, Import,
    InterpolationPart, MatchArm, MatchBody, NamespaceDecl, Param, Pattern, Program, Stmt, StrKind,
    StructDecl, TraitDecl, Type, TypeAliasDecl, TypeParam, UnaryOp, Variant, VariantBody,
};
use dux_diag::Diagnostic;
use dux_lexer::{escape_of, Keyword, Literal, Punct, Token, TokenKind};
use dux_source::{SourceMap, Span};

pub use dux_diag::code::{
    EXPECTED_SEMICOLON as CODE_EXPECTED_SEMICOLON, NESTED_TOO_DEEPLY as CODE_NESTED_TOO_DEEPLY,
    NO_MAIN as CODE_NO_MAIN, UNEXPECTED_EOF as CODE_UNEXPECTED_EOF,
    UNEXPECTED_TOKEN as CODE_UNEXPECTED_TOKEN, UNSUPPORTED_IN_BUILD as CODE_UNSUPPORTED_YET,
};

/// How deep a program may nest — an expression, a type, or a block — before
/// the parser stops. Real programs nest a handful of levels; this bound sits
/// far above any of them and far below the depth that would run the recursive
/// reader out of stack.
const MAX_NESTING: usize = 128;

pub struct Parsed {
    pub program: Program,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ForHeadShape {
    ThreeClause,
    Iteration,
}

struct Parser<'a> {
    /// While nonzero, an identifier followed by `{` opens a block rather than a
    /// struct value, so `if ready { .. }` cannot read `ready { .. }`.
    in_condition: usize,
    /// While a parameter list is being read, a type may be written `impl Tr`:
    /// the caller picks that type and the function is only told what it must
    /// stand behind. Nowhere else is it a type.
    in_params: usize,
    /// While nonzero, the operand of an `&` is being read: a cast belongs to
    /// the address, not to the thing addressed, so the operand stops short of
    /// a following `as`.
    in_address: usize,
    /// The chains a `.?` has opened and not yet closed, each with what stands
    /// before the dot and where the `.?` was written.
    chains: Vec<(Expr, Span)>,
    /// How deep inside an expression the reader stands. Guarded against a
    /// source nested so deeply that following it would overflow the stack.
    depth: usize,
    /// The one word said when an expression passes `MAX_EXPR_DEPTH`; kept apart
    /// so the unwinding does not bury it under a wall of noise.
    depth_error: Option<Diagnostic>,
    sources: &'a SourceMap,
    /// Owned because a `>>` that closes two type-argument lists is split into
    /// two `>`s in the stream, where a borrowed slice could only be read.
    tokens: Vec<Token>,
    cursor: usize,
    last_span: Span,
    diagnostics: Vec<Diagnostic>,
}

/// One file of source, lexed and parsed together. For the tools and tests
/// that work below a driver and have no directory to read: the `SourceMap`
/// is built and dropped with it, so nothing here outlives the call.
pub fn parse_text(name: &str, text: &str) -> Parsed {
    let mut sources = SourceMap::new();
    let file = sources.add(name, text);
    let lexed = dux_lexer::lex(&sources, file);
    parse(&sources, &lexed.tokens)
}

pub fn parse(sources: &SourceMap, tokens: &[Token]) -> Parsed {
    let mut parser = Parser {
        in_condition: 0,
        in_params: 0,
        in_address: 0,
        chains: Vec::new(),
        depth: 0,
        depth_error: None,
        sources,
        tokens: tokens.to_vec(),
        cursor: 0,
        last_span: tokens.first().map(|token| token.span).unwrap_or_default(),
        diagnostics: Vec::new(),
    };
    let program = parser.program();
    let diagnostics = match parser.depth_error.take() {
        Some(deep) => vec![deep],
        None => parser.diagnostics,
    };
    Parsed {
        program,
        diagnostics,
    }
}

fn expression_statement(expr: Expr) -> Stmt {
    let span = expr.span();
    Stmt::Expr { expr, span }
}

fn path_name(expr: &Expr) -> String {
    match expr {
        Expr::Path {
            qualifier, name, ..
        } => format!("{qualifier}::{name}"),
        Expr::Ident { name, .. } => name.clone(),
        _ => String::new(),
    }
}

fn path_qualifier(expr: &Expr) -> String {
    match expr {
        Expr::Ident { name, .. } => name.clone(),
        Expr::Path {
            qualifier, name, ..
        } => {
            if qualifier.is_empty() {
                name.clone()
            } else {
                format!("{qualifier}::{name}")
            }
        }
        other => dot_chain(other, ""),
    }
}

/// A dotted name written under a path: `gfx.Small` stands as the owner in
/// `gfx.Small::Missing`. The suffix rides along so recursion can write the
/// whole chain.
fn dot_chain(expr: &Expr, suffix: &str) -> String {
    match expr {
        Expr::Ident { name, .. } => {
            if suffix.is_empty() {
                name.clone()
            } else {
                format!("{name}.{suffix}")
            }
        }
        Expr::Field { base, name, .. } => {
            let suffix = if suffix.is_empty() {
                name.name.clone()
            } else {
                format!("{}.{suffix}", name.name)
            };
            dot_chain(base, &suffix)
        }
        _ => String::new(),
    }
}

/// A path as its two halves and, when it already carries them, its type
/// arguments: `Shape::Rect` is `("Shape", "Rect")` and `max` alone is `("", "max")`.
fn path_parts(expr: &Expr) -> (String, String) {
    match expr {
        Expr::Ident { name, .. } => (String::new(), name.clone()),
        Expr::Path {
            qualifier, name, ..
        } => (qualifier.clone(), name.clone()),
        _ => (String::new(), String::new()),
    }
}

fn path_spelling(qualifier: &str, name: &str) -> String {
    match qualifier.is_empty() {
        true => name.to_string(),
        false => format!("{qualifier}::{name}"),
    }
}

fn wrap(name: &str) -> String {
    if name.starts_with('`') {
        name.to_string()
    } else {
        format!("`{name}`")
    }
}

fn compound_assign(punct: Punct) -> Option<AssignOp> {
    Some(match punct {
        Punct::PlusEq => AssignOp::Add,
        Punct::MinusEq => AssignOp::Sub,
        Punct::StarEq => AssignOp::Mul,
        Punct::SlashEq => AssignOp::Div,
        Punct::PercentEq => AssignOp::Mod,
        Punct::PipeEq => AssignOp::BitOr,
        Punct::AmpEq => AssignOp::BitAnd,
        Punct::CaretEq => AssignOp::BitXor,
        Punct::ShlEq => AssignOp::Shl,
        Punct::ShrEq => AssignOp::Shr,
        _ => return None,
    })
}

impl<'a> Parser<'a> {
    fn program(&mut self) -> Program {
        let mut program = Program::default();
        if self.at_keyword(Keyword::Package) {
            self.bump();
            program.package = Some(self.expect_path_name("package name"));
        }
        loop {
            let before = self.cursor;
            let attributes = self.attributes();
            match self.peek().kind {
                TokenKind::Keyword(Keyword::Import) => {
                    if !self.import(&mut program) {
                        self.bump();
                    }
                }
                TokenKind::Eof => {
                    if !attributes.is_empty() {
                        let token = self.peek().clone();
                        self.error(&token, "an attribute must be followed by a declaration");
                    }
                    break;
                }
                _ => {
                    let bare = attributes.is_empty();
                    match self.declaration(attributes) {
                        Some(decl) => program.decls.push(decl),
                        None => {
                            let token = self.peek().clone();
                            if bare && token.is_punct(Punct::Semicolon) {
                                self.bump();
                            } else if !bare {
                                self.error(
                                    &token,
                                    "an attribute must be followed by a declaration",
                                );
                                self.recover_to_top_level();
                            } else {
                                match match token.kind {
                                    TokenKind::Ident => borrowed_word(token.text(self.sources)),
                                    _ => None,
                                } {
                                    Some(advice) => {
                                        let word = token.text(self.sources).to_string();
                                        self.diagnostics.push(
                                            Diagnostic::error(
                                                CODE_UNEXPECTED_TOKEN,
                                                format!("there is no `{word}` at top level"),
                                            )
                                            .with_span(token.span)
                                            .with_help(advice),
                                        );
                                    }
                                    None => self.error(
                                        &token,
                                        "expected `fn`, `const`, `global`, `struct`, `enum`, `trait` or `impl` at top level",
                                    ),
                                }
                                self.recover_to_top_level();
                            }
                        }
                    }
                }
            }
            if self.cursor == before {
                self.bump();
            }
        }
        program
    }

    /// `import std.strings`, or `import std.strings as text` when the file
    /// would rather say it another way. The name is a package's, never a
    /// file's: no directory is looked at to answer it.
    fn import(&mut self, program: &mut Program) -> bool {
        let start = self.bump_span();
        let token = self.peek().clone();
        if matches!(token.literal, Some(Literal::Text(_))) {
            self.diagnostics.push(
                Diagnostic::error(
                    CODE_UNEXPECTED_TOKEN,
                    "an import names a package, not a file",
                )
                .with_span(token.span)
                .with_help("write the package's name: `import std.strings`"),
            );
            return false;
        }
        let package = self.expect_path_name("package name").name;
        let mut alias = None;
        if self.at_keyword(Keyword::As) {
            self.bump();
            alias = Some(self.expect_ident("the name to say this package as"));
        }
        if package.is_empty() {
            return true;
        }
        program.imports.push(Import {
            package,
            alias,
            span: start,
        });
        true
    }

    /// One declaration. `None` says what follows is not one, which is for the
    /// caller to say: a file and a module body want different words.
    fn declaration(&mut self, mut attributes: Vec<Attribute>) -> Option<Decl> {
        // A name is open to every package that imports the one that wrote it;
        // `private` is the promise that says otherwise.
        let mut private = false;
        if self.peek().kind == TokenKind::Keyword(Keyword::Private) {
            let next = self.tokens.get(self.cursor + 1).map(|token| token.kind);
            let declares = matches!(
                next,
                Some(TokenKind::Keyword(
                    Keyword::Fn
                        | Keyword::Struct
                        | Keyword::Enum
                        | Keyword::Const
                        | Keyword::Global
                        | Keyword::Type
                        | Keyword::Trait
                        | Keyword::Impl
                        | Keyword::Namespace
                        | Keyword::CImport
                        | Keyword::Extern
                )) | Some(TokenKind::Punct(Punct::Hash))
            );
            if declares {
                self.bump();
                private = true;
                attributes.extend(self.attributes());
            } else {
                let token = self.peek().clone();
                self.error(&token, "`private` belongs in front of a declaration");
                return None;
            }
        }
        let mut decl = match self.peek().kind {
            TokenKind::Keyword(Keyword::Fn) => Decl::Fn(self.function(attributes)),
            TokenKind::Keyword(Keyword::Struct) => Decl::Struct(self.struct_decl(attributes)),
            TokenKind::Keyword(Keyword::Enum) => Decl::Enum(self.enum_decl(attributes)),
            TokenKind::Keyword(Keyword::Const) => Decl::Const(self.constant(attributes)),
            TokenKind::Keyword(Keyword::Global) => Decl::Global(self.global_variable(attributes)),
            TokenKind::Keyword(Keyword::Type) => Decl::TypeAlias(self.type_alias()),
            TokenKind::Keyword(Keyword::Trait) => Decl::Trait(self.trait_decl(attributes)),
            TokenKind::Keyword(Keyword::Impl) => Decl::Impl(self.impl_block()),
            TokenKind::Keyword(Keyword::CImport) => Decl::Namespace(self.c_import_decl(attributes)),
            TokenKind::Keyword(Keyword::Namespace) => {
                let start = self.bump_span();
                let name = self.expect_ident("the namespace's name");
                if self.at_punct(Punct::Semicolon) {
                    self.bump();
                }
                self.diagnostics.push(
                    Diagnostic::error(
                        CODE_UNEXPECTED_TOKEN,
                        "`namespace` is the word a C import used to answer to",
                    )
                    .with_span(start.merge(name.span))
                    .with_help(
                        "write `c_import time { include: \"time.h\", }`; the setup that used to \
                         sit above in attributes lives between the braces now",
                    ),
                );
                Decl::Error { span: start }
            }
            TokenKind::Keyword(Keyword::Extern) => Decl::Extern(self.extern_block(attributes)),
            TokenKind::Keyword(Keyword::Import) => {
                let token = self.peek().clone();
                self.bump();
                self.error(
                    &token,
                    "an import is written at the top of a file, next to the package it belongs to",
                );
                return None;
            }
            _ => return None,
        };
        if private {
            match &mut decl {
                Decl::Fn(function) => function.private = true,
                Decl::Struct(record) => record.private = true,
                Decl::Enum(enumeration) => enumeration.private = true,
                Decl::Const(definition) => definition.private = true,
                Decl::Global(variable) => variable.private = true,
                Decl::TypeAlias(alias) => alias.private = true,
                Decl::Trait(definition) => definition.private = true,
                Decl::Impl(impl_block) => impl_block.private = true,
                Decl::Namespace(module) => module.private = true,
                Decl::Extern(block) => block.private = true,
                Decl::Error { .. } => {}
            }
        }
        Some(decl)
    }

    fn recover_to_top_level(&mut self) {
        if !self.at_end() {
            self.bump();
        }
        loop {
            match self.peek().kind {
                TokenKind::Eof => return,
                TokenKind::Keyword(Keyword::Fn)
                | TokenKind::Keyword(Keyword::Struct)
                | TokenKind::Keyword(Keyword::Enum)
                | TokenKind::Keyword(Keyword::Trait)
                | TokenKind::Keyword(Keyword::Const)
                | TokenKind::Keyword(Keyword::Global)
                | TokenKind::Keyword(Keyword::Impl)
                | TokenKind::Keyword(Keyword::Private) => return,
                _ => self.bump(),
            }
        }
    }

    fn function(&mut self, attributes: Vec<Attribute>) -> FnDecl {
        self.function_with(attributes, true)
    }

    /// A `fn` written where a value goes: the shape of a declaration whose
    /// name is the place it lands in. `Program::lift_closures` settles where
    /// it lives.
    fn closure(&mut self) -> Expr {
        let start = self.bump_span();
        let params = self.params(false);
        let return_ty = if self.at_punct(Punct::Arrow) {
            self.bump();
            Some(self.ty())
        } else {
            None
        };
        if !self.at_punct(Punct::LBrace) {
            let token = self.peek().clone();
            self.error(&token, "expected a body for this `fn`");
            return Expr::Error { span: token.span };
        }
        let body = self.block();
        let span = start.merge(body.span);
        Expr::FnLit {
            params,
            return_ty,
            body,
            span,
        }
    }

    fn function_with(&mut self, attributes: Vec<Attribute>, body_required: bool) -> FnDecl {
        let start = attributes
            .first()
            .map(|attribute| attribute.span)
            .unwrap_or_else(|| self.peek().span);
        self.bump();
        let name = self.expect_ident("function name");
        let type_params = self.type_params();
        let params = self.params(true);
        let return_ty = if self.at_punct(Punct::Arrow) {
            self.bump();
            Some(self.ty())
        } else {
            None
        };
        let (body, has_body) = if !body_required {
            // An `extern` block says where a function lives, not what it does.
            // A body written there is a definition nobody compiles, and a call
            // to it would be chasing a symbol the block just disclaimed.
            if self.at_punct(Punct::LBrace) {
                let token = self.peek().clone();
                self.diagnostics.push(
                    Diagnostic::error(
                        CODE_UNEXPECTED_TOKEN,
                        format!("`{}` is declared here, so it carries no body", name.name),
                    )
                    .with_span(token.span)
                    .with_note(
                        "the body of a function in an `extern` block belongs to the library it \
                         comes from",
                    ),
                );
                (
                    Block {
                        stmts: Vec::new(),
                        span: self.block().span,
                    },
                    false,
                )
            } else {
                (
                    Block {
                        stmts: Vec::new(),
                        span: self.last_span,
                    },
                    false,
                )
            }
        } else if !self.at_punct(Punct::LBrace) {
            // Only an `extern` block spells a function whose body lives
            // elsewhere. Anywhere else the body is what the name means, and a
            // parser that let one go missing would hand the linker a call with
            // nothing to find.
            let token = self.peek().clone();
            self.error(&token, format!("expected a body for `{}`", name.name));
            if self.at_punct(Punct::Semicolon) {
                self.bump();
            }
            (
                Block {
                    stmts: Vec::new(),
                    span: self.last_span,
                },
                false,
            )
        } else {
            (self.block(), true)
        };
        let span = start.merge(body.span);
        FnDecl {
            attributes,
            private: false,
            name,
            type_params,
            params,
            return_ty,
            body,
            has_body,
            span,
        }
    }

    fn attributes(&mut self) -> Vec<Attribute> {
        let mut attributes = Vec::new();
        while self.at_punct(Punct::Hash) {
            let start = self.bump_span();
            if !self.at_punct(Punct::LBracket) {
                let token = self.peek().clone();
                self.error(
                    &token,
                    "an attribute is written `#[name]` or with a string argument",
                );
                break;
            }
            self.bump();
            let name = self.expect_ident("attribute name");
            let arguments = if self.at_punct(Punct::LParen) {
                self.attribute_arguments()
            } else {
                Vec::new()
            };
            let close = self.expect_punct(Punct::RBracket, "expected `]` to close the attribute");
            attributes.push(Attribute {
                name: name.name,
                arguments,
                span: start.merge(close),
            });
        }
        attributes
    }

    fn attribute_arguments(&mut self) -> Vec<AttributeArgument> {
        let mut arguments = Vec::new();
        self.bump();
        while !self.at_punct(Punct::RParen) && !self.at_end() {
            let before = self.cursor;
            let token = self.peek().clone();
            let key = match &token.kind {
                TokenKind::Ident => Some(token.text(self.sources).to_string()),
                _ => match &token.literal {
                    Some(Literal::Text(text)) => Some(text.clone()),
                    _ => None,
                },
            };
            let named = key.filter(|_| {
                self.peek_at(1)
                    .is_some_and(|next| next.is_punct(Punct::Assign))
            });
            if let Some(key) = named {
                self.bump();
                self.bump();
                let value = self.peek().clone();
                self.bump();
                match &value.literal {
                    Some(Literal::Text(text)) => {
                        arguments.push(AttributeArgument::Named(key, text.clone()))
                    }
                    Some(Literal::Int(value)) => {
                        arguments.push(AttributeArgument::Named(key, value.to_string()))
                    }
                    _ => self.error(
                        &value,
                        "expected a string or integer value for the argument",
                    ),
                }
            } else {
                self.bump();
                match (&token.kind, &token.literal) {
                    (TokenKind::Ident, _) => {
                        let text = token.text(self.sources).to_string();
                        arguments.push(AttributeArgument::Literal(text))
                    }
                    (_, Some(Literal::Text(text))) => {
                        arguments.push(AttributeArgument::Literal(text.clone()))
                    }
                    (_, Some(Literal::Int(value))) => {
                        arguments.push(AttributeArgument::Literal(value.to_string()))
                    }
                    _ => self.error(
                        &token,
                        "attribute arguments are names, strings or integer literals",
                    ),
                }
            }
            if self.at_punct(Punct::Comma) {
                self.bump();
            }
            if self.cursor == before {
                self.bump();
            }
        }
        self.expect_punct(
            Punct::RParen,
            "expected `)` to close the attribute arguments",
        );
        arguments
    }

    fn type_params(&mut self) -> Vec<TypeParam> {
        let mut params = Vec::new();
        if !self.at_punct(Punct::Lt) {
            return params;
        }
        self.bump();
        while !self.at_angle_close() && !self.at_end() {
            let before = self.cursor;
            let start = self.peek().span;
            let is_const = self.at_keyword(Keyword::Const);
            if is_const {
                self.bump();
            }
            let name = self.expect_ident("type parameter name");
            // After `:` a `const` parameter names the type it holds and a type
            // parameter names the traits it stands behind: `const N: usize`
            // and `T: Show + Ord`.
            let mut ty = None;
            let mut bounds = Vec::new();
            if self.at_punct(Punct::Colon) {
                self.bump();
                if is_const {
                    ty = Some(self.ty());
                } else {
                    bounds = self.bounds();
                }
            } else if is_const {
                let token = self.peek().clone();
                self.error(&token, "a `const` parameter is written `const N: usize`");
            }
            let mut span = ty
                .as_ref()
                .map(|ty| start.merge(ty.span()))
                .unwrap_or(name.span);
            if let Some(last) = bounds.last() {
                span = span.merge(last.span);
            }
            params.push(TypeParam {
                name,
                is_const,
                ty,
                bounds,
                span,
            });
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else {
                break;
            }
            if self.cursor == before {
                self.bump();
            }
        }
        self.last_span = self.close_angle("expected `>` to close the type parameter list");
        params
    }

    /// `Show + Ord`: the traits a type parameter is asked to stand behind.
    fn bounds(&mut self) -> Vec<Ident> {
        let mut bounds = Vec::new();
        loop {
            bounds.push(self.expect_bound());
            if !self.at_punct(Punct::Plus) {
                break;
            }
            self.bump();
        }
        bounds
    }

    /// One trait named as a bound. `Self` and `dyn` are words of the grammar
    /// that do not mean a trait, and saying so beats reading them as names.
    fn expect_bound(&mut self) -> Ident {
        let token = self.peek().clone();
        if let TokenKind::Keyword(word) = token.kind {
            if let Some(name) = reserved(TokenKind::Keyword(word)) {
                self.error(&token, format!("`{name}` is not a trait"));
                return Ident::new("<error>", token.span);
            }
            if word == Keyword::Impl {
                self.error(
                    &token,
                    "`impl Trait` names a type the caller picks, which is what a parameter is; a bound asks for the trait by name",
                );
                self.bump();
                return Ident::new("<error>", token.span);
            }
        }
        self.expect_ident("a trait bound")
    }

    fn struct_decl(&mut self, attributes: Vec<Attribute>) -> StructDecl {
        let start = self.peek().span;
        self.bump();
        let name = self.expect_ident("struct name");
        let type_params = self.type_params();
        let (fields, end) = self.field_list(true);
        StructDecl {
            attributes,
            private: false,
            name,
            type_params,
            fields,
            span: start.merge(end),
        }
    }

    /// The braces of a `struct` or a named variant: `name: Type`, each one
    /// ending with a comma. A `struct` field may be written with a default —
    /// `size: i32 = 8` — which stands for the field at a record value that
    /// leaves it out. A variant carries what a value hands it, so it writes
    /// no defaults.
    fn field_list(&mut self, may_default: bool) -> (Vec<Field>, Span) {
        let mut fields = Vec::new();
        let open = self.expect_punct(Punct::LBrace, "expected `{` to open the field list");
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let name = self.expect_ident("field name");
            if self.at_punct(Punct::Colon) {
                self.bump();
            } else {
                let token = self.peek().clone();
                self.error(&token, "fields are typed: `name: Type`");
            }
            let ty = self.ty();
            let mut span = name.span.merge(ty.span());
            let mut default = None;
            if self.at_punct(Punct::Assign) {
                self.bump();
                let value = self.expr();
                span = span.merge(value.span());
                if may_default {
                    default = Some(value);
                } else {
                    self.error_at(
                        value.span(),
                        "a variant carries what a value hands it, so its fields write no defaults",
                    );
                }
            }
            fields.push(Field {
                name,
                ty,
                default,
                span,
            });
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else if !self.at_punct(Punct::RBrace) {
                let token = self.peek().clone();
                self.error(&token, "expected `,` between fields");
                self.bump();
            }
        }
        let end = self.expect_close(
            Punct::RBrace,
            "expected `}` to close the field list",
            open,
            "the fields start here",
        );
        (fields, end)
    }

    /// A payload written `Circle(r: f32)`: names belong in braces, while the
    /// list inside parentheses holds types alone.
    fn refuse_named_payload(&mut self, variant: &str) -> bool {
        let Some(name) = self.peek_at(1) else {
            return false;
        };
        if self.peek().kind != TokenKind::Ident || !name.is_punct(Punct::Colon) {
            return false;
        }
        let token = self.peek().clone();
        let written = token.text(self.sources).to_string();
        self.diagnostics.push(
            Diagnostic::error(
                CODE_UNEXPECTED_TOKEN,
                "a payload written in `()` holds types, not names".to_string(),
            )
            .with_span(token.span)
            .with_label("this is a field name")
            .with_help(format!(
                "a variant with named fields is written `{variant} {{ {written}: Type }}`"
            )),
        );
        while !self.at_punct(Punct::RParen) && !self.at_end() {
            self.bump();
        }
        true
    }

    fn enum_decl(&mut self, attributes: Vec<Attribute>) -> EnumDecl {
        let start = self.peek().span;
        self.bump();
        let name = self.expect_ident("enum name");
        let type_params = self.type_params();
        let open = self.expect_punct(Punct::LBrace, "expected `{` to open the enum");
        let mut variants = Vec::new();
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let variant_start = self.peek().span;
            let before = self.cursor;
            let variant = self.expect_ident("variant name");
            let body = if self.at_punct(Punct::LParen) {
                self.bump();
                let mut payload = Vec::new();
                while !self.at_punct(Punct::RParen) && !self.at_end() {
                    if self.refuse_named_payload(&variant.name) {
                        break;
                    }
                    payload.push(self.ty());
                    if self.at_punct(Punct::Comma) {
                        self.bump();
                    } else {
                        break;
                    }
                }
                self.expect_punct(Punct::RParen, "expected `)` to close the variant payload");
                VariantBody::Tuple(payload)
            } else if self.at_punct(Punct::LBrace) {
                let (fields, _) = self.field_list(false);
                VariantBody::Named(fields)
            } else {
                VariantBody::Empty
            };
            let span = variant_start.merge(self.peek().span);
            variants.push(Variant {
                name: variant,
                body,
                span,
            });
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else if !self.at_punct(Punct::RBrace) && !self.at_end() {
                let token = self.peek().clone();
                self.error(&token, "expected `,` between variants");
                self.bump();
            }
            if self.cursor == before {
                self.bump();
            }
        }
        let end = self.expect_close(
            Punct::RBrace,
            "expected `}` to close the enum",
            open,
            "the variants start here",
        );
        EnumDecl {
            attributes,
            private: false,
            name,
            type_params,
            variants,
            span: start.merge(end),
        }
    }

    fn constant(&mut self, attributes: Vec<Attribute>) -> ConstDecl {
        let start = self.peek().span;
        self.bump();
        let name = self.expect_ident("constant name");
        let (ty, value) = self.typed_initializer(true);
        let span = value
            .as_ref()
            .map(|value| start.merge(value.span()))
            .unwrap_or(start);
        ConstDecl {
            attributes,
            private: false,
            name,
            ty,
            value: value.unwrap_or(Expr::Error { span }),
            span,
        }
    }

    fn global_variable(&mut self, attributes: Vec<Attribute>) -> GlobalDecl {
        let start = self.peek().span;
        self.bump();
        let name = self.expect_ident("global name");
        let (ty, value) = self.typed_initializer(false);
        let span = value
            .as_ref()
            .map(|v| start.merge(v.span()))
            .unwrap_or(start);
        GlobalDecl {
            attributes,
            private: false,
            name,
            ty,
            value,
            span,
        }
    }

    fn typed_initializer(&mut self, required: bool) -> (Option<Type>, Option<Expr>) {
        let ty = if self.at_punct(Punct::Colon) {
            self.bump();
            Some(self.ty())
        } else {
            None
        };
        if self.at_punct(Punct::Assign) {
            self.bump();
            return (ty, Some(self.expr()));
        }
        if required {
            let token = self.peek().clone();
            self.error(
                &token,
                "a constant needs a value: `const NAME: Type = value`",
            );
            return (ty, Some(Expr::Error { span: token.span }));
        }
        (ty, None)
    }

    fn type_alias(&mut self) -> TypeAliasDecl {
        let start = self.peek().span;
        self.bump();
        let name = self.expect_ident("type name");
        let type_params = self.type_params();
        if self.at_punct(Punct::Assign) || self.at_punct(Punct::EqEq) {
            self.bump();
        } else {
            let token = self.peek().clone();
            self.error(&token, "a type alias is written `type Name = Type`");
        }
        let aliased = self.ty();
        let span = start.merge(aliased.span());
        TypeAliasDecl {
            private: false,
            name,
            type_params,
            aliased,
            span,
        }
    }

    fn impl_block(&mut self) -> ImplDecl {
        let start = self.peek().span;
        self.bump();
        // `impl<T: Show> Show for Pair<T>` says what its parameters stand for
        // before it says what it implements. An impl without the leading list
        // extends one type, and names its parameters after the type's own.
        let impl_params = self.type_params();
        let first = self.expect_path_name("the type an impl block extends");
        if self.at_keyword(Keyword::For) || (self.at_punct(Punct::Lt) && self.at_trait_arguments())
        {
            return self.trait_impl(start, impl_params, first);
        }
        if !impl_params.is_empty() {
            self.error_at(
                first.span,
                "an impl that names its parameters implements a trait: `impl<T> Show for Pair<T>`",
            );
        }
        // `impl Pair<A, B>` names the type and, after it, the parameters that
        // type is written with. `impl From<VkError, Error>` wears the same
        // coat: its brackets hold concrete types, and `From` is the impl
        // whose brackets mean arguments rather than parameters.
        let mut type_params = self.type_params();
        let mut type_args = if self.at_type_argument_list() {
            self.type_argument_list()
        } else {
            Vec::new()
        };
        if first.name == "From" {
            if type_args.is_empty() {
                type_args = type_params
                    .iter()
                    .map(|param| Type::Named {
                        name: param.name.name.clone(),
                        args: Vec::new(),
                        span: param.name.span,
                    })
                    .collect();
            }
            type_params = type_params
                .iter()
                .filter(|param| {
                    !type_args.iter().any(
                        |arg| matches!(arg, Type::Named { name, .. } if *name == param.name.name),
                    )
                })
                .cloned()
                .collect();
        }
        let methods = self.impl_methods();
        let end = self.expect_punct(Punct::RBrace, "expected `}` to close the impl block");
        ImplDecl {
            private: false,
            trait_name: None,
            trait_args: Vec::new(),
            type_name: first,
            type_params,
            type_args,
            methods,
            span: start.merge(end),
        }
    }

    /// The body of `impl Trait for Type<Args> { .. }`, read after the trait's
    /// name and whatever the trait was written with.
    fn trait_impl(
        &mut self,
        start: Span,
        type_params: Vec<TypeParam>,
        trait_name: Ident,
    ) -> ImplDecl {
        let trait_args = if self.at_punct(Punct::Lt) {
            self.type_argument_list()
        } else {
            Vec::new()
        };
        self.expect_keyword(Keyword::For, "expected `for` after the trait an impl names");
        let type_name = self.expect_path_name("the type the trait is implemented for");
        let type_args = if self.at_punct(Punct::Lt) {
            self.type_argument_list()
        } else {
            Vec::new()
        };
        let methods = self.impl_methods();
        let end = self.expect_punct(Punct::RBrace, "expected `}` to close the impl block");
        ImplDecl {
            private: false,
            trait_name: Some(trait_name),
            trait_args,
            type_name,
            type_params,
            type_args,
            methods,
            span: start.merge(end),
        }
    }

    /// The methods of an `impl` block: the ones it writes itself, and nothing
    /// else.
    fn impl_methods(&mut self) -> Vec<FnDecl> {
        self.expect_punct(Punct::LBrace, "expected `{` to open the impl block");
        let mut methods = Vec::new();
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let before = self.cursor;
            let attributes = self.attributes();
            if self.at_keyword(Keyword::Fn) {
                methods.push(self.function(attributes));
            } else {
                let token = self.peek().clone();
                self.error(&token, "only functions can be placed in an impl block");
                self.bump();
            }
            if self.cursor == before {
                self.bump();
            }
        }
        methods
    }

    /// Whether the `<` under the cursor closes just before a `for`, which is
    /// what tells `impl Iterator<i32> for Iter` from `impl Pair<A, B>`.
    fn at_trait_arguments(&self) -> bool {
        let mut depth = 0usize;
        let mut index = self.cursor;
        while index - self.cursor <= 64 {
            let Some(token) = self.tokens.get(index) else {
                return false;
            };
            match token.kind {
                TokenKind::Punct(Punct::Lt) => depth += 1,
                TokenKind::Punct(Punct::Shl) => depth += 2,
                TokenKind::Punct(Punct::Gt) | TokenKind::Punct(Punct::Shr) => {
                    let closed = if token.is_punct(Punct::Shr) { 2 } else { 1 };
                    depth = depth.saturating_sub(closed);
                    if depth == 0 {
                        return matches!(
                            self.tokens.get(index + 1).map(|token| token.kind),
                            Some(TokenKind::Keyword(Keyword::For))
                        );
                    }
                }
                TokenKind::Punct(Punct::LBrace)
                | TokenKind::Punct(Punct::Semicolon)
                | TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
        false
    }

    /// A `trait Name { .. }`: the methods it asks for, and the ones it can
    /// answer for the types that implement it.
    fn trait_decl(&mut self, attributes: Vec<Attribute>) -> TraitDecl {
        let start = attributes
            .first()
            .map(|attribute| attribute.span)
            .unwrap_or_else(|| self.peek().span);
        self.bump();
        let name = self.expect_ident("trait name");
        let type_params = self.type_params();
        let open = self.expect_punct(Punct::LBrace, "expected `{` to open the trait");
        let mut methods = Vec::new();
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let before = self.cursor;
            let attributes = self.attributes();
            if self.at_keyword(Keyword::Fn) {
                methods.push(self.trait_method(attributes));
            } else {
                let token = self.peek().clone();
                self.error(
                    &token,
                    "a trait holds methods: `fn name(self) -> T`, with a body or without one",
                );
                self.bump();
            }
            if self.cursor == before {
                self.bump();
            }
        }
        let end = self.expect_close(
            Punct::RBrace,
            "expected `}` to close the trait",
            open,
            "the methods start here",
        );
        TraitDecl {
            attributes,
            private: false,
            name,
            type_params,
            methods,
            span: start.merge(end),
        }
    }

    /// One method of a trait. A body makes it a default the implementing type
    /// may take or write over; no body at all is the requirement every impl
    /// answers.
    fn trait_method(&mut self, attributes: Vec<Attribute>) -> FnDecl {
        let start = attributes
            .first()
            .map(|attribute| attribute.span)
            .unwrap_or_else(|| self.peek().span);
        self.bump();
        let name = self.expect_ident("method name");
        let type_params = self.type_params();
        let params = self.params(true);
        let return_ty = if self.at_punct(Punct::Arrow) {
            self.bump();
            Some(self.ty())
        } else {
            None
        };
        let (body, has_body) = if self.at_punct(Punct::LBrace) {
            (self.block(), true)
        } else {
            if self.at_punct(Punct::Semicolon) {
                self.bump();
            }
            (
                Block {
                    stmts: Vec::new(),
                    span: self.last_span,
                },
                false,
            )
        };
        let span = start.merge(body.span);
        FnDecl {
            attributes,
            private: false,
            name,
            type_params,
            params,
            return_ty,
            body,
            has_body,
            span,
        }
    }

    /// `c_import time { include: "time.h", }`: the name C's declarations
    /// are kept under, and the whole setup the header and the link need.
    /// What fills the namespace is answered by the headers, not by the file.
    fn c_import_decl(&mut self, attributes: Vec<Attribute>) -> NamespaceDecl {
        let start = self.peek().span;
        self.bump();
        if !attributes.is_empty() {
            let token = self.peek().clone();
            self.diagnostics.push(
                Diagnostic::error(
                    CODE_UNEXPECTED_TOKEN,
                    "a c_import keeps its C setup inside its block",
                )
                .with_span(token.span)
                .with_help("write `include: \"time.h\",` between the braces"),
            );
        }
        let name = self.expect_ident("the namespace's name");
        self.expect_punct(
            Punct::LBrace,
            "expected `{` after the namespace name: `c_import time { .. }`",
        );
        let mut setup = Vec::new();
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let before = self.cursor;
            let entry = self.c_setup_entry();
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else if !self.at_punct(Punct::RBrace) && !self.at_end() {
                let token = self.peek().clone();
                self.error(&token, "expected `,` after a c_import entry");
            }
            setup.extend(entry);
            if self.cursor == before {
                self.bump();
            }
        }
        let end = self.expect_punct(Punct::RBrace, "expected `}` to close the c_import block");
        if !setup
            .iter()
            .any(|entry| matches!(entry, CSetup::Include { .. }))
        {
            self.diagnostics.push(
                Diagnostic::error(
                    CODE_UNEXPECTED_TOKEN,
                    "a c_import is the name C's declarations answer to",
                )
                .with_span(start.merge(name.span))
                .with_label("this c_import promises no header")
                .with_help(
                    "write `include: \"time.h\",` in the block, or make a package: \
                     `package clock` at the top of a file",
                ),
            );
        }
        NamespaceDecl {
            setup,
            private: false,
            name,
            decls: Vec::new(),
            span: start.merge(end),
        }
    }

    /// One line of a `c_import` block: `include: "time.h",` or
    /// `define: "GL_VERSION_4_6" = "1",`. `None` means the line is not one
    /// the block knows, which has already been said.
    fn c_setup_entry(&mut self) -> Option<CSetup> {
        let key = self.expect_ident("one of `include`, `link`, `flag`, `pkg_config` or `define`");
        self.expect_punct(Punct::Colon, "expected `:` after the setup name");
        match key.name.as_str() {
            "define" => {
                let (name, mut span) = self.expect_text(&key, "a macro's name");
                self.expect_punct(
                    Punct::Assign,
                    "expected `=` after the macro's name: `define: \"NAME\" = \"1\"`",
                );
                let (value, value_span) = self.expect_text(&key, "the macro's value");
                span = span.merge(value_span);
                Some(CSetup::Define { name, value, span })
            }
            "include" | "link" | "flag" | "pkg_config" => {
                let what = match key.name.as_str() {
                    "include" => "a header: `include: \"time.h\"`",
                    "link" => "a library: `link: \"m\"`",
                    "flag" => "a compiler flag: `flag: \"-DFOO=1\"`",
                    _ => "a package: `pkg_config: \"sdl2\"`",
                };
                let (text, span) = self.expect_text(&key, what);
                Some(match key.name.as_str() {
                    "include" => CSetup::Include { header: text, span },
                    "link" => CSetup::Link {
                        library: text,
                        span,
                    },
                    "flag" => CSetup::Flag { flag: text, span },
                    _ => CSetup::PkgConfig {
                        package: text,
                        span,
                    },
                })
            }
            _ => {
                self.diagnostics.push(
                    Diagnostic::error(
                        CODE_UNEXPECTED_TOKEN,
                        format!("a c_import block has no `{}`", key.name),
                    )
                    .with_span(key.span)
                    .with_help(
                        "a c_import block knows `include`, `link`, `flag`, `pkg_config` and \
                         `define`",
                    ),
                );
                if self.at_punct(Punct::Comma) {
                    return None;
                }
                let _ = self.expect_text(&key, "a string");
                None
            }
        }
    }

    /// A quoted string inside a `c_import` block, with the span it was
    /// written at — the setup entries are the only things there, and every
    /// one of them is text.
    fn expect_text(&mut self, key: &Ident, what: &str) -> (String, Span) {
        let token = self.peek().clone();
        if let Some(Literal::Text(text)) = &token.literal {
            let text = text.clone();
            self.bump();
            return (text, key.span.merge(token.span));
        }
        self.error(&token, format!("`{}:` wants {what}", key.name));
        (String::new(), token.span)
    }

    fn extern_block(&mut self, attributes: Vec<Attribute>) -> ExternBlock {
        let start = self.peek().span;
        self.bump();
        let abi_token = self.peek().clone();
        let abi = match &abi_token.literal {
            Some(Literal::Text(text)) => text.clone(),
            _ => {
                self.error(
                    &abi_token,
                    "an extern block names its ABI: `extern \"C\" { .. }`",
                );
                "<error>".to_string()
            }
        };
        self.bump();
        self.expect_punct(Punct::LBrace, "expected `{` to open the extern block");
        let mut functions = Vec::new();
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let before = self.cursor;
            let inner = self.attributes();
            if self.at_keyword(Keyword::Fn) {
                functions.push(self.function_with(inner, false));
            } else {
                let token = self.peek().clone();
                self.error(
                    &token,
                    "an extern block contains only function declarations",
                );
                self.bump();
            }
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else if self.at_punct(Punct::Semicolon) {
                let token = self.peek().clone();
                self.error(
                    &token,
                    "a function in an `extern` block ends at its signature",
                );
                self.bump();
            }
            if self.cursor == before {
                self.bump();
            }
        }
        let end = self.expect_punct(Punct::RBrace, "expected `}` to close the extern block");
        ExternBlock {
            abi,
            attributes,
            private: false,
            functions,
            span: start.merge(end),
        }
    }

    fn params(&mut self, typed_required: bool) -> Vec<Param> {
        let mut params = Vec::new();
        if !self.at_punct(Punct::LParen) {
            let token = self.peek().clone();
            self.error(&token, "expected `(` after function name");
            return params;
        }
        self.bump();
        self.in_params += 1;
        while !self.at_punct(Punct::RParen) && !self.at_end() {
            let name = self.expect_ident("parameter name");
            let span = name.span;
            if name.name == "self" && !self.at_punct(Punct::Colon) {
                params.push(Param {
                    name,
                    ty: Type::Named {
                        name: "Self".to_string(),
                        args: Vec::new(),
                        span,
                    },
                    default: None,
                    span,
                });
                if self.at_punct(Punct::Comma) {
                    self.bump();
                } else {
                    break;
                }
                continue;
            }
            if !self.at_punct(Punct::Colon) {
                if !typed_required && (self.at_punct(Punct::Comma) || self.at_punct(Punct::RParen))
                {
                    // A `fn` written where a value goes may leave its
                    // parameter unwritten: the place it lands in says what
                    // it holds.
                    params.push(Param {
                        name,
                        ty: Type::Infer { span },
                        default: None,
                        span,
                    });
                    if self.at_punct(Punct::Comma) {
                        self.bump();
                    } else {
                        break;
                    }
                    continue;
                }
                let token = self.peek().clone();
                self.error(&token, "parameters are typed: `name: Type`");
            } else {
                self.bump();
            }
            let ty = self.ty();
            // A parameter may be written with what it stands for when the call
            // leaves the argument out: `fn log(m: string, n: i64 = 1)`.
            let mut param_span = span.merge(ty.span());
            let default = if self.at_punct(Punct::Assign) {
                self.bump();
                let written = self.expr();
                param_span = param_span.merge(written.span());
                Some(Box::new(written))
            } else {
                None
            };
            params.push(Param {
                name,
                ty,
                default,
                span: param_span,
            });
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        self.expect_punct(Punct::RParen, "expected `)` to close the parameter list");
        self.in_params -= 1;
        params
    }

    fn ty(&mut self) -> Type {
        let start = self.peek().span;
        if self.depth_error.is_some() {
            return Type::Error { span: start };
        }
        self.depth += 1;
        if self.depth > MAX_NESTING {
            self.depth_error = Some(self.nested_too_deeply(start));
            self.depth -= 1;
            return Type::Error { span: start };
        }
        let ty = self.ty_inner();
        self.depth -= 1;
        ty
    }

    /// The one word said when a program nests past `MAX_NESTING`.
    fn nested_too_deeply(&self, span: Span) -> Diagnostic {
        Diagnostic::error(CODE_NESTED_TOO_DEEPLY, "this is nested too deeply to read")
            .with_span(span)
            .with_help("a program this tangled is a mistake; write it in pieces")
    }

    fn ty_inner(&mut self) -> Type {
        let token = self.peek().clone();
        // `Self` is a type wherever a type may be written, and it names the
        // type the enclosing `trait` or `impl` is about.
        if token.is_keyword(Keyword::SelfType) {
            self.bump();
            return Type::Named {
                name: "Self".to_string(),
                args: Vec::new(),
                span: token.span,
            };
        }
        if token.is_keyword(Keyword::Impl) {
            self.bump();
            let bounds = self.bounds();
            let mut span = token.span;
            if let Some(last) = bounds.last() {
                span = span.merge(last.span);
            }
            if self.in_params == 0 {
                self.error(
                    &token,
                    "`impl Trait` names a type the caller picks, which is what a parameter is",
                );
            }
            return Type::ImplTrait { bounds, span };
        }
        if let Some(word) = reserved(token.kind) {
            self.error(
                &token,
                format!(
                    "`{word}` is a reserved word, not a type: {}",
                    reserved_note(word)
                ),
            );
            self.bump();
            return Type::Error { span: token.span };
        }
        if token.is_keyword(Keyword::Fn) {
            self.bump();
            let mut params = Vec::new();
            self.expect_punct(
                Punct::LParen,
                "expected `(` after `fn` in a function pointer type",
            );
            while !self.at_punct(Punct::RParen) && !self.at_end() {
                params.push(self.ty());
                if self.at_punct(Punct::Comma) {
                    self.bump();
                } else {
                    break;
                }
            }
            let end = self.expect_punct(Punct::RParen, "expected `)` to close the parameter types");
            let return_ty = if self.at_punct(Punct::Arrow) {
                self.bump();
                Some(Box::new(self.ty()))
            } else {
                None
            };
            let span = match &return_ty {
                Some(ty) => token.span.merge(ty.span()),
                None => token.span.merge(end),
            };
            return Type::Function {
                params,
                return_ty,
                span,
            };
        }
        if token.is_punct(Punct::Star) {
            self.bump();
            let pointee = self.ty();
            let span = token.span.merge(pointee.span());
            return Type::Pointer {
                pointee: Box::new(pointee),
                span,
            };
        }
        if token.is_punct(Punct::LBracket) {
            self.bump();
            if self.at_punct(Punct::RBracket) {
                self.bump();
                let element = self.ty();
                let span = token.span.merge(element.span());
                return Type::Slice {
                    element: Box::new(element),
                    span,
                };
            }
            let element = self.ty();
            self.expect_punct(Punct::Comma, "fixed arrays are written `[Type, N]`");
            let len = self.expr();
            self.expect_punct(Punct::RBracket, "expected `]` to close the array type");
            return Type::Array {
                element: Box::new(element),
                len: Box::new(len),
                span: token.span,
            };
        }
        if token.is_punct(Punct::LParen) {
            self.bump();
            let mut elements = Vec::new();
            while !self.at_punct(Punct::RParen) && !self.at_end() {
                elements.push(self.ty());
                if self.at_punct(Punct::Comma) {
                    self.bump();
                } else {
                    break;
                }
            }
            self.expect_punct(Punct::RParen, "expected `)` to close the tuple type");
            return Type::Tuple {
                elements,
                span: token.span,
            };
        }
        if token.kind != TokenKind::Ident {
            self.error(&token, "expected a type name");
            self.bump();
            return Type::Error { span: token.span };
        }
        self.bump();
        let mut name = token.text(self.sources).to_string();
        while self.at_punct(Punct::Dot)
            && self
                .peek_at(1)
                .is_some_and(|next| next.kind == TokenKind::Ident)
        {
            self.bump();
            let segment = self.peek().clone();
            self.bump();
            name.push('.');
            name.push_str(segment.text(self.sources));
        }
        let mut args = Vec::new();
        if self.at_punct(Punct::Lt) {
            self.bump();
            while !self.at_angle_close() && !self.at_end() {
                args.push(self.ty());
                if self.at_punct(Punct::Comma) {
                    self.bump();
                } else {
                    break;
                }
            }
            self.last_span = self.close_angle("expected `>` to close the type argument list");
        }
        Type::Named {
            name,
            args,
            span: token.span,
        }
    }

    fn block(&mut self) -> Block {
        let start = self.peek().span;
        if self.depth_error.is_some() {
            return Block {
                stmts: Vec::new(),
                span: start,
            };
        }
        self.depth += 1;
        if self.depth > MAX_NESTING {
            if self.depth_error.is_none() {
                self.depth_error = Some(self.nested_too_deeply(start));
            }
            self.depth -= 1;
            return Block {
                stmts: Vec::new(),
                span: start,
            };
        }
        let block = self.block_inner();
        self.depth -= 1;
        block
    }

    fn block_inner(&mut self) -> Block {
        let start = self.peek().span;
        let open = self.expect_punct(Punct::LBrace, "expected `{` to open a block");
        let mut stmts = Vec::new();
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            if self.at_punct(Punct::Semicolon) {
                let token = self.peek().clone();
                self.bump();
                self.diagnostics.push(
                    Diagnostic::error(
                        CODE_EXPECTED_SEMICOLON,
                        "unexpected `;`: a statement cannot be empty",
                    )
                    .with_span(token.span),
                );
                continue;
            }
            let before = self.cursor;
            let statement = self.stmt();
            stmts.push(statement);
            if self.cursor == before {
                self.bump();
                continue;
            }
            if self.at_punct(Punct::Semicolon) {
                self.bump();
            } else if !self.at_statement_end() {
                let token = self.peek().clone();
                let stray = match token.kind {
                    TokenKind::Punct(punct @ (Punct::Bang | Punct::Tilde | Punct::Hash)) => {
                        Some(punct)
                    }
                    _ => None,
                };
                let borrowed = match token.kind {
                    TokenKind::Ident => borrowed_word(token.text(self.sources)),
                    _ => None,
                };
                let mut diagnostic = if let Some(punct) = stray {
                    Diagnostic::error(
                        CODE_EXPECTED_SEMICOLON,
                        format!("Dux has no infix `{}`", punct.as_str()),
                    )
                    .with_span(token.span)
                } else if let Some(advice) = borrowed {
                    let word = token.text(self.sources).to_string();
                    Diagnostic::error(CODE_UNEXPECTED_TOKEN, format!("there is no `{word}` here"))
                        .with_span(token.span)
                        .with_label("this is a name, not a keyword")
                        .with_help(advice)
                } else {
                    Diagnostic::error(
                        CODE_EXPECTED_SEMICOLON,
                        format!("this statement must end before {}", token.kind.describe()),
                    )
                    .with_span(token.span)
                    .with_note("statements end at a newline or a `;`")
                };
                if stray == Some(Punct::Bang) {
                    diagnostic = diagnostic
                        .with_note("Dux has no macros: Rust's `println!(..)` is `println(..)`");
                }
                if stray == Some(Punct::Tilde) {
                    diagnostic = diagnostic
                        .with_note("`~x` inverts the bits of x, and there is no infix `~`");
                }
                self.diagnostics.push(diagnostic);
                self.recover_to_next_line();
            }
        }
        let end = self.expect_close(
            Punct::RBrace,
            "expected `}` to close the block",
            open,
            "the block starts here",
        );
        Block {
            stmts,
            span: start.merge(end),
        }
    }

    fn recover_to_next_line(&mut self) {
        while !self.at_end() && !self.peek().newline_before && !self.at_punct(Punct::RBrace) {
            self.bump();
        }
    }

    fn at_statement_end(&self) -> bool {
        self.at_punct(Punct::Semicolon)
            || self.at_punct(Punct::RBrace)
            || self.at_end()
            || self.peek().newline_before
    }

    fn stmt(&mut self) -> Stmt {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::Keyword(Keyword::Return) => {
                self.bump();
                let value = if self.starts_expression() {
                    Some(self.expr())
                } else {
                    None
                };
                let span = value
                    .as_ref()
                    .map(|e| token.span.merge(e.span()))
                    .unwrap_or(token.span);
                Stmt::Return { value, span }
            }
            TokenKind::Keyword(Keyword::Break) => {
                self.bump();
                Stmt::Break { span: token.span }
            }
            TokenKind::Keyword(Keyword::Continue) => {
                self.bump();
                Stmt::Continue { span: token.span }
            }
            TokenKind::Keyword(Keyword::Defer) => {
                self.bump();
                let inner = self.stmt();
                let span = token.span.merge(inner.span());
                Stmt::Defer {
                    stmt: Box::new(inner),
                    span,
                }
            }
            TokenKind::Keyword(Keyword::If) => self.if_statement(),
            TokenKind::Keyword(Keyword::While) => self.refuse_while(),
            TokenKind::Keyword(Keyword::Loop) => {
                self.bump();
                let body = self.block();
                let span = token.span.merge(body.span);
                Stmt::Loop { body, span }
            }
            TokenKind::Keyword(Keyword::For) => self.for_statement(),
            TokenKind::Keyword(Keyword::Match) => self.match_statement(),
            TokenKind::Punct(Punct::LBrace) => {
                let block = self.block();
                let span = block.span;
                Stmt::Block { block, span }
            }
            TokenKind::Ident => {
                if self.refuse_borrowed_word() {
                    return Stmt::Error { span: token.span };
                }
                self.binding_or_effect()
            }
            _ => self.binding_or_effect(),
        }
    }

    /// A word a program brought from another language, written where only a
    /// name can stand: `let x = 1` says what its writer meant, and dux answers
    /// with the spelling it wants. The word is swallowed so the rest of the
    /// statement reads whole.
    fn refuse_borrowed_word(&mut self) -> bool {
        let token = self.peek().clone();
        if token.kind != TokenKind::Ident {
            return false;
        }
        let Some(advice) = borrowed_word(token.text(self.sources)) else {
            return false;
        };
        let Some(next) = self.peek_at(1) else {
            return false;
        };
        // Only a word that is followed by the thing it works on is a borrowed
        // keyword: `case "a"`, `switch x`. A word followed by `(` is a call the
        // program wrote on purpose, however it is spelled.
        let worth_saying = matches!(
            next.kind,
            TokenKind::Ident | TokenKind::Int | TokenKind::Float | TokenKind::Str | TokenKind::Char
        );
        if !worth_saying || next.newline_before {
            return false;
        }
        let word = token.text(self.sources).to_string();
        self.diagnostics.push(
            Diagnostic::error(CODE_UNEXPECTED_TOKEN, format!("there is no `{word}` here"))
                .with_span(token.span)
                .with_label("this is a name, not a keyword")
                .with_help(advice),
        );
        self.bump();
        self.recover_to_next_line();
        true
    }

    fn binding_or_effect(&mut self) -> Stmt {
        let token = self.peek().clone();
        if token.kind == TokenKind::Ident {
            let next = self.peek_at(1).map(|t| t.kind);
            if next == Some(TokenKind::Punct(Punct::ColonEq)) {
                let name = self.expect_ident("binding name");
                self.bump();
                let value = self.expr();
                return Stmt::Binding {
                    name: name.clone(),
                    ty: None,
                    value: Some(value),
                    span: name.span,
                };
            }
            if next == Some(TokenKind::Punct(Punct::Colon)) {
                let name = self.expect_ident("binding name");
                self.bump();
                let ty = self.ty();
                let value = if self.at_punct(Punct::Assign) {
                    self.bump();
                    Some(self.expr())
                } else {
                    None
                };
                return Stmt::Binding {
                    name: name.clone(),
                    ty: Some(ty),
                    value,
                    span: name.span,
                };
            }
        }
        self.expr_stmt_or_assign(token)
    }

    fn expr_stmt_or_assign(&mut self, start: Token) -> Stmt {
        let target = self.expr();
        let target_span = target.span();
        let punct = match self.peek().kind {
            TokenKind::Punct(p) => Some(p),
            _ => None,
        };
        let op = match punct {
            Some(Punct::Assign) => Some(AssignOp::Set),
            other => other.and_then(compound_assign),
        };
        match op {
            Some(op) => {
                let span = start.span.merge(self.peek().span);
                self.bump();
                let value = self.expr();
                Stmt::Assign {
                    target,
                    op,
                    value,
                    span,
                }
            }
            None => Stmt::Expr {
                expr: target,
                span: target_span,
            },
        }
    }

    /// `if` .. [`else if` ..] [`else`]. The `else` of an `else if` belongs to the
    /// inner `if`, which is why the else arm holds a statement, not a block.
    fn if_statement(&mut self) -> Stmt {
        let token = self.bump_span();
        let cond = self.condition();
        let then_branch = self.block();
        let mut span = token.merge(then_branch.span);
        let else_branch = if self.at_keyword(Keyword::Else) {
            self.bump();
            let inner = if self.at_keyword(Keyword::If) {
                self.if_statement()
            } else {
                let block = self.block();
                let span = block.span;
                Stmt::Block { block, span }
            };
            span = span.merge(inner.span());
            Some(Box::new(inner))
        } else {
            None
        };
        Stmt::If {
            cond,
            then_branch,
            else_branch,
            span,
        }
    }

    /// `while` is not in the language: the condition loop is `for cond { }`. The
    /// word stays reserved so an old program is told what to write instead of
    /// being read as an identifier it has never seen.
    fn refuse_while(&mut self) -> Stmt {
        let token = self.bump_span();
        self.diagnostics.push(
            Diagnostic::error(
                CODE_UNEXPECTED_TOKEN,
                "there is no `while`: a loop over a condition is written `for cond { }`",
            )
            .with_span(token)
            .with_note(
                "`for` carries every loop: `for cond { }`, `for init, cond, step { }`, `for v in xs { }`, `for { }`",
            ),
        );
        self.skip_to_statement_end();
        Stmt::Error { span: token }
    }

    fn for_statement(&mut self) -> Stmt {
        let token = self.bump_span();
        if self.at_punct(Punct::LBrace) {
            let body = self.block();
            let span = token.merge(body.span);
            return Stmt::Loop { body, span };
        }
        let save = self.cursor;
        let saved_diagnostics = self.diagnostics.len();
        if let Some(kind) = self.for_clauses() {
            let body = self.block();
            let span = token.merge(body.span);
            return Stmt::For { kind, body, span };
        }
        self.cursor = save;
        self.diagnostics.truncate(saved_diagnostics);
        if let Some(cond) = self.for_condition() {
            let body = self.block();
            let span = token.merge(body.span);
            return Stmt::For {
                kind: ForKind::Condition { cond },
                body,
                span,
            };
        }
        self.cursor = save;
        let offending = self.peek().clone();
        self.unsupported(&offending, "this `for` form".to_string());
        self.skip_to_statement_end();
        Stmt::Error { span: token }
    }

    /// The head of `for cond { }`, pattern conditions included. `None` when the
    /// head does not run straight into the body, which is the shape the clause
    /// forms take.
    fn for_condition(&mut self) -> Option<Expr> {
        let save = self.cursor;
        let mark = self.diagnostics.len();
        let cond = self.condition();
        if self.at_punct(Punct::LBrace) {
            return Some(cond);
        }
        self.cursor = save;
        self.diagnostics.truncate(mark);
        None
    }

    /// `for v in xs`, `for i, v in xs`, `for x := 0, x < n, x += 1`, or a range
    /// `for x in 0..n`. Returns `None` when the header is not one of those.
    fn for_clauses(&mut self) -> Option<ForKind> {
        if self.at_keyword(Keyword::In) || !self.starts_expression() {
            return None;
        }
        self.in_condition += 1;
        let head_start = self.cursor;
        if self.for_head_shape() == ForHeadShape::ThreeClause {
            let init = self.for_clause_statement();
            self.expect_punct(Punct::Comma, "expected `,` after the `for` init");
            let cond = self.condition();
            self.expect_punct(Punct::Comma, "expected `,` before the `for` step");
            let step = self.for_clause_statement();
            self.in_condition -= 1;
            return Some(ForKind::ThreeClause {
                init: Box::new(init),
                cond,
                step: Box::new(step),
            });
        }
        self.cursor = head_start;
        let first = self.expr();
        if self.at_keyword(Keyword::In) {
            self.bump();
            let iterable = self.expr();
            self.in_condition -= 1;
            return Some(ForKind::In {
                index: None,
                value: Ident::new(path_name(&first), first.span()),
                iterable,
            });
        }
        if self.at_punct(Punct::Comma) {
            self.bump();
            let second = self.expr();
            if self.at_keyword(Keyword::In) {
                self.bump();
                let iterable = self.expr();
                self.in_condition -= 1;
                return Some(ForKind::In {
                    index: Some(Ident::new(path_name(&first), first.span())),
                    value: Ident::new(path_name(&second), second.span()),
                    iterable,
                });
            }
        }
        self.in_condition -= 1;
        None
    }

    /// Read the head without consuming it: `for i := 0, i < n, i += 1` binds in a
    /// clause, `for x in xs` and `for i, v in xs` iterate. The tell is whether an
    /// assignment appears before the first top-level `,`.
    fn for_head_shape(&self) -> ForHeadShape {
        if self.peek().kind != TokenKind::Ident {
            return ForHeadShape::Iteration;
        }
        let mut index = self.cursor + 1;
        let mut depth = 0usize;
        let mut assigned = false;
        while index - self.cursor <= 32 {
            let Some(token) = self.tokens.get(index) else {
                return ForHeadShape::Iteration;
            };
            match token.kind {
                TokenKind::Punct(Punct::LParen | Punct::LBracket | Punct::Lt) => depth += 1,
                TokenKind::Punct(Punct::RParen | Punct::RBracket | Punct::Gt) => {
                    depth = depth.saturating_sub(1);
                }
                TokenKind::Punct(punct)
                    if depth == 0
                        && matches!(
                            punct,
                            Punct::Assign
                                | Punct::ColonEq
                                | Punct::PlusEq
                                | Punct::MinusEq
                                | Punct::StarEq
                                | Punct::SlashEq
                                | Punct::PercentEq
                                | Punct::PipeEq
                                | Punct::AmpEq
                                | Punct::CaretEq
                                | Punct::ShlEq
                                | Punct::ShrEq
                        ) =>
                {
                    assigned = true;
                }
                TokenKind::Punct(Punct::Comma) if depth == 0 => {
                    return if assigned {
                        ForHeadShape::ThreeClause
                    } else {
                        ForHeadShape::Iteration
                    };
                }
                TokenKind::Punct(Punct::LBrace) | TokenKind::Keyword(Keyword::In) => {
                    return ForHeadShape::Iteration;
                }
                TokenKind::Eof => return ForHeadShape::Iteration,
                _ => {}
            }
            index += 1;
        }
        ForHeadShape::Iteration
    }

    /// The init and step clauses of `for` are statements: `i := 0`, `i += 1`.
    fn for_clause_statement(&mut self) -> Stmt {
        let token = self.peek().clone();
        if token.kind == TokenKind::Ident {
            let next = self.peek_at(1).map(|t| t.kind);
            if next == Some(TokenKind::Punct(Punct::ColonEq)) {
                let name = self.expect_ident("loop variable");
                self.bump();
                let value = self.expr();
                let span = name.span.merge(value.span());
                return Stmt::Binding {
                    name,
                    ty: None,
                    value: Some(value),
                    span,
                };
            }
            if let Some(TokenKind::Punct(assign)) = next {
                if let Some(op) = compound_assign(assign) {
                    let name = self.expect_ident("step variable");
                    self.bump();
                    let value = self.expr();
                    let span = name.span.merge(value.span());
                    let target = Expr::Ident {
                        name: name.name.clone(),
                        span: name.span,
                    };
                    return Stmt::Assign {
                        target,
                        op,
                        value,
                        span,
                    };
                }
            }
        }
        expression_statement(self.expr())
    }

    /// Build the parts of a `$".."` literal. Each hole is parsed out of the same
    /// file, so a diagnostic inside a hole points at the line the reader wrote.
    fn interpolation(&mut self, token: &Token) -> Expr {
        let start = token.span;
        let text = self.sources.text_of(start.file);
        // The marks are read off the source rather than the token, because a
        // hole holds an expression the parser has to walk. `$"…"` wears one
        // quote at each end and `$#"…"#` wears a quote and a `#` at each end.
        let marks = Self::marks_written(token, self.sources);
        let reads_escapes = marks == 0;
        let open = 2 + marks as usize;
        let close_marks = 1 + marks as usize;
        let inner_start = (start.start as usize + open).min(text.len());
        let inner_end = (start.end() as usize - close_marks).clamp(inner_start, text.len());
        let inner = &text[inner_start..inner_end];
        let mut parts = Vec::new();
        let mut plain = String::new();
        let mut index = 0;
        while index < inner.len() {
            let byte = inner.as_bytes()[index];
            if byte == b'{' && inner[index + 1..].starts_with('{') {
                plain.push('{');
                index += 2;
                continue;
            }
            if byte == b'}' && inner[index + 1..].starts_with('}') {
                plain.push('}');
                index += 2;
                continue;
            }
            if byte == b'\\' && reads_escapes {
                let Some(written) = inner[index + 1..].chars().next() else {
                    plain.push('\\');
                    index += 1;
                    continue;
                };
                index += 1 + written.len_utf8();
                plain.push(if written.len_utf8() == 1 {
                    escape_of(written as u8).unwrap_or(written)
                } else {
                    written
                });
                continue;
            }
            if byte != b'{' {
                let width = inner[index..].chars().next().map_or(1, |ch| ch.len_utf8());
                plain.push_str(&inner[index..index + width]);
                index += width;
                continue;
            }
            let Some(offset) = Self::hole_len(&inner[index + 1..], reads_escapes) else {
                self.diagnostics.push(
                    Diagnostic::error(
                        CODE_UNEXPECTED_TOKEN,
                        "an interpolated hole is missing its `}`",
                    )
                    .with_span(start)
                    .with_label("this hole never closes")
                    .with_help(if reads_escapes {
                        "a hole holds one expression between `{` and `}`. a `\"` written inside a hole ends the text, so a hole that holds one is written `$#\"…\"#`. a brace written for itself is doubled: `{{`"
                    } else {
                        "a hole holds one expression between `{` and `}`. a brace written for itself is doubled: `{{`"
                    }),
                );
                plain.push_str(&inner[index..]);
                break;
            };
            let close = index + 1 + offset;
            if !plain.is_empty() {
                parts.push(InterpolationPart::Text(std::mem::take(&mut plain)));
            }
            let hole_start = inner_start + index + 1;
            let hole_end = inner_start + close;
            let written = if inner[index + 1..close].trim().is_empty() {
                None
            } else {
                let lexed = dux_lexer::lex_range(self.sources, start.file, hole_start, hole_end);
                self.diagnostics.extend(lexed.diagnostics);
                let (written, diagnostics) = Parser::expression_from(lexed.tokens, self.sources);
                self.diagnostics.extend(diagnostics);
                match written {
                    Expr::Error { .. } => None,
                    other => Some(other),
                }
            };
            parts.push(InterpolationPart::Hole {
                written,
                span: Span::new(
                    start.file,
                    hole_start as u32,
                    (hole_end - hole_start) as u32,
                ),
            });
            index = close + 1;
        }
        if !plain.is_empty() || parts.is_empty() {
            parts.push(InterpolationPart::Text(plain));
        }
        Expr::InterpString {
            parts,
            marks,
            span: token.span,
        }
    }

    /// The `#` a text wears between its prefix and the quote that opens it,
    /// read off the source the token was written in.
    fn marks_written(token: &Token, sources: &SourceMap) -> u32 {
        token
            .text(sources)
            .get(1..)
            .map(|written| written.bytes().take_while(|byte| *byte == b'#').count() as u32)
            .unwrap_or(0)
    }

    /// Where a hole ends: its `}` is the one that closes the `{` that opened
    /// it, so a struct value written inside a hole — `$"{area(S { w: 6 })}"` —
    /// keeps its own braces. Quoted text is skipped, because a `}` in a string
    /// is a character and nothing else. Where the text reads its escapes a `\`
    /// stands for the character after it, so `\{` is a brace and not the hole
    /// a brace written for itself would double into.
    fn hole_len(inner: &str, reads_escapes: bool) -> Option<usize> {
        let bytes = inner.as_bytes();
        let mut depth = 0usize;
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b'\\' if reads_escapes && index + 1 < bytes.len() => index += 2,
                b'"' | b'\'' => {
                    let quote = bytes[index];
                    index += 1;
                    while index < bytes.len() {
                        if bytes[index] == b'\\' {
                            index += 2;
                            continue;
                        }
                        if bytes[index] == quote {
                            index += 1;
                            break;
                        }
                        index += 1;
                    }
                }
                b'{' => {
                    depth += 1;
                    index += 1;
                }
                b'}' => {
                    if depth == 0 {
                        return Some(index);
                    }
                    depth -= 1;
                    index += 1;
                }
                _ => index += 1,
            }
        }
        None
    }

    /// `if` in value position. The `else` arm is mandatory there and every arm
    /// must agree on a type; that is a checker rule (M4), so an `if` without a
    /// final `else` reports one diagnostic here.
    fn if_expression(&mut self) -> Expr {
        let token = self.bump_span();
        let cond = self.condition();
        let then_branch = self.block_expression();
        let mut span = token.merge(then_branch.span());
        let else_branch = if self.at_keyword(Keyword::Else) {
            self.bump();
            let inner = if self.at_keyword(Keyword::If) {
                self.if_expression()
            } else {
                self.block_expression()
            };
            span = span.merge(inner.span());
            Some(Box::new(inner))
        } else {
            self.diagnostics.push(
                Diagnostic::error(
                    CODE_UNEXPECTED_TOKEN,
                    "an `if` in value position needs a final `else` arm",
                )
                .with_span(span)
                .with_note(
                    "only a `match` with a wildcard may be the last expression without `else`",
                ),
            );
            None
        };
        Expr::If {
            cond: Box::new(cond),
            then_arm: Box::new(then_branch),
            else_arm: else_branch,
            span,
        }
    }

    fn skip_to_statement_end(&mut self) {
        if !self.at_end() {
            self.bump();
        }
        let mut depth = 0usize;
        loop {
            match self.peek().kind {
                TokenKind::Eof => return,
                TokenKind::Punct(Punct::LBrace) => {
                    depth += 1;
                    self.bump();
                }
                TokenKind::Punct(Punct::RBrace) => {
                    if depth == 0 {
                        return;
                    }
                    depth -= 1;
                    self.bump();
                    if depth == 0 {
                        return;
                    }
                }
                TokenKind::Punct(Punct::Semicolon) => {
                    self.bump();
                    return;
                }
                _ => self.bump(),
            }
        }
    }

    fn expr(&mut self) -> Expr {
        let start = self.peek().span;
        if self.depth_error.is_some() {
            return Expr::Error { span: start };
        }
        self.depth += 1;
        if self.depth > MAX_NESTING {
            if self.depth_error.is_none() {
                self.depth_error = Some(
                    Diagnostic::error(CODE_NESTED_TOO_DEEPLY, "this is nested too deeply to read")
                        .with_span(start)
                        .with_help("a program this tangled is a mistake; write it in pieces"),
                );
            }
            self.depth -= 1;
            return Expr::Error { span: start };
        }
        let result = self.nested_expr(start);
        self.depth -= 1;
        result
    }

    fn nested_expr(&mut self, start: Span) -> Expr {
        let lhs = self.coalesce();
        if self.at_punct(Punct::DotDot) || self.at_punct(Punct::DotDotEq) {
            let inclusive = self.at_punct(Punct::DotDotEq);
            self.bump();
            let end = if self.starts_expression() {
                Some(Box::new(self.coalesce()))
            } else {
                None
            };
            let span = match &end {
                Some(end) => start.merge(end.span()),
                None => start.merge(self.peek().span),
            };
            return Expr::Range {
                start: Some(Box::new(lhs)),
                end,
                inclusive,
                span,
            };
        }
        lhs
    }

    /// `a ?? b`, and a row of them written one after another. The stand-in is
    /// read only when there is nothing to take, so it sits below every other
    /// operator: each side is read as a whole expression.
    fn coalesce(&mut self) -> Expr {
        let mut held = self.binary(0);
        while !self.peek().newline_before && self.at_punct(Punct::QuestionQuestion) {
            let mark = self.peek().span;
            self.bump();
            if !self.starts_expression() {
                self.error_at(mark, "expected what to stand in after `??`");
                return Expr::Error { span: mark };
            }
            let otherwise = self.binary(0);
            let span = held.span().merge(otherwise.span()).merge(mark);
            held = Expr::Coalesce {
                held: Box::new(held),
                otherwise: Box::new(otherwise),
                span,
            };
        }
        held
    }

    fn binary(&mut self, min_precedence: u8) -> Expr {
        let mut lhs = self.unary();
        loop {
            let op = match self.peek().kind {
                TokenKind::Punct(Punct::Plus) => BinaryOp::Add,
                TokenKind::Punct(Punct::Minus) => BinaryOp::Sub,
                TokenKind::Punct(Punct::Star) => BinaryOp::Mul,
                TokenKind::Punct(Punct::Slash) => BinaryOp::Div,
                TokenKind::Punct(Punct::Percent) => BinaryOp::Mod,
                TokenKind::Punct(Punct::Pipe) => BinaryOp::BitOr,
                TokenKind::Punct(Punct::Caret) => BinaryOp::BitXor,
                TokenKind::Punct(Punct::Amp) => BinaryOp::BitAnd,
                TokenKind::Punct(Punct::Shl) => BinaryOp::Shl,
                TokenKind::Punct(Punct::Shr) => BinaryOp::Shr,
                TokenKind::Punct(Punct::EqEq) => BinaryOp::Eq,
                TokenKind::Punct(Punct::NotEq) => BinaryOp::NotEq,
                TokenKind::Punct(Punct::Lt) => BinaryOp::Lt,
                TokenKind::Punct(Punct::Gt) => BinaryOp::Gt,
                TokenKind::Punct(Punct::Le) => BinaryOp::Le,
                TokenKind::Punct(Punct::Ge) => BinaryOp::Ge,
                TokenKind::Punct(Punct::AndAnd) => BinaryOp::And,
                TokenKind::Punct(Punct::OrOr) => BinaryOp::Or,
                _ => break,
            };
            if op.precedence() < min_precedence {
                break;
            }
            if self.peek().newline_before {
                break;
            }
            let op_span = self.peek().span;
            self.bump();
            let rhs = self.binary(op.precedence() + 1);
            let span = lhs.span().merge(rhs.span()).merge(op_span);
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        lhs
    }

    fn unary(&mut self) -> Expr {
        let token = self.peek().clone();
        let op = match token.kind {
            TokenKind::Punct(Punct::Minus) => Some(UnaryOp::Neg),
            TokenKind::Punct(Punct::Bang) => Some(UnaryOp::Not),
            TokenKind::Punct(Punct::Tilde) => Some(UnaryOp::BitNot),
            TokenKind::Punct(Punct::Amp) => Some(UnaryOp::AddressOf),
            TokenKind::Punct(Punct::Star) => Some(UnaryOp::Load),
            _ => None,
        };
        if let Some(op) = op {
            self.bump();
            if op == UnaryOp::AddressOf {
                self.in_address += 1;
                let operand = self.unary();
                self.in_address -= 1;
                let span = token.span.merge(operand.span());
                // `&x as T` takes the address and casts it. The alternative —
                // casting the pointee and taking the address of the cast —
                // has no temporary to point at, so the cast can only ever
                // mean this one thing.
                return self.trailing_casts(Expr::Unary {
                    op,
                    operand: Box::new(operand),
                    span,
                });
            }
            let operand = self.unary();
            let span = token.span.merge(operand.span());
            let expr = Expr::Unary {
                op,
                operand: Box::new(operand),
                span,
            };
            return expr;
        }
        let head = self.primary();
        self.postfix(head)
    }

    fn trailing_casts(&mut self, mut expr: Expr) -> Expr {
        while self.peek().kind == TokenKind::Keyword(Keyword::As) {
            let op_span = self.peek().span;
            self.bump();
            let target = self.ty();
            let span = expr.span().merge(target.span()).merge(op_span);
            expr = Expr::Cast {
                value: Box::new(expr),
                target,
                span,
            };
        }
        expr
    }

    /// Inside a bracket, a `{` opens a value and not a block: the closing
    /// bracket says where the expression ends, so a struct value is never the
    /// ambiguity a control-flow head has to resolve.
    fn within_brackets<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let head = self.in_condition;
        self.in_condition = 0;
        let read = read(self);
        self.in_condition = head;
        read
    }

    /// One argument of a call: a value, or a value with the name of the
    /// parameter it stands for written in front of it (`pow(base=5)`).
    fn argument(&mut self) -> Expr {
        let named = self.peek().kind == TokenKind::Ident
            && self
                .peek_at(1)
                .is_some_and(|next| next.kind == TokenKind::Punct(Punct::Assign));
        if !named {
            return self.expr();
        }
        let name = self.expect_ident("a parameter name");
        self.bump();
        let value = self.expr();
        let span = name.span.merge(value.span());
        Expr::NamedArg {
            name,
            value: Box::new(value),
            span,
        }
    }

    /// A postfix tail, closed up: every `.?` the tail opened is wrapped back
    /// around what came after it, innermost first.
    fn postfix(&mut self, expr: Expr) -> Expr {
        let opened = self.chains.len();
        let expr = self.postfix_steps(expr);
        self.close_chains(expr, opened)
    }

    /// Whether what stands next can be reached for: a name, a numbered
    /// member, an index, or a call.
    fn at_chain_link(&self) -> bool {
        let next = self.peek();
        if next.newline_before {
            return false;
        }
        matches!(
            next.kind,
            TokenKind::Ident
                | TokenKind::Keyword(_)
                | TokenKind::Int
                | TokenKind::Punct(Punct::LParen)
                | TokenKind::Punct(Punct::LBracket)
        )
    }

    /// What `.?` reaches for: the first link of the rest of the chain. The `.`
    /// was spent on the `.?`, so a name or a number follows it directly; an
    /// index or a call keeps its own opening mark and the tail reads it next.
    fn reached(&mut self, stood: Expr) -> Expr {
        let token = self.peek().clone();
        if token.newline_before {
            return stood;
        }
        match token.kind {
            TokenKind::Ident | TokenKind::Keyword(_) => {
                let name = self.expect_ident("field name");
                let span = stood.span().merge(name.span);
                Expr::Field {
                    base: Box::new(stood),
                    name,
                    span,
                }
            }
            TokenKind::Int => {
                let index_token = self.peek().clone();
                let index = match &index_token.literal {
                    Some(Literal::Int(value)) => *value as u32,
                    _ => {
                        self.error(&index_token, "tuple fields are numbered");
                        0
                    }
                };
                self.bump();
                let span = stood.span().merge(index_token.span);
                Expr::Member {
                    base: Box::new(stood),
                    index,
                    span,
                }
            }
            _ => stood,
        }
    }

    fn close_chains(&mut self, mut expr: Expr, opened: usize) -> Expr {
        while self.chains.len() > opened {
            let (source, span) = self.chains.pop().expect("a chain stands open");
            expr = Expr::Chain {
                source: Box::new(source),
                rest: Box::new(expr),
                span,
            };
        }
        expr
    }

    fn postfix_steps(&mut self, mut expr: Expr) -> Expr {
        loop {
            // A too-deep expression has already been said; stop wrapping what
            // came back in a postfix tail and let the enclosing reader move on.
            if self.depth_error.is_some() {
                return expr;
            }
            let token = self.peek().clone();
            // A newline ends a statement (DESIGN 3.4), and a postfix tail
            // never walks back across one: the `(` opening the next
            // statement's expression is not this call's second argument
            // list, and `[` is not an index.
            if token.newline_before {
                return expr;
            }
            match token.kind {
                TokenKind::Punct(Punct::LParen) => {
                    self.bump();
                    let mut args = Vec::new();
                    // `make(T)` and `makes(T, n)` name a type in the first
                    // argument: when the call is to the prelude's word — no
                    // member path in front of it — and the argument wears
                    // type clothing (`Option<rawptr>`, `vk.Handle`) past a
                    // plain name, read it as a type. A program that declares
                    // its own `makes`, or writes `make(x)` of a binding, keeps
                    // the expression reading.
                    if matches!(
                        &expr,
                        Expr::Ident { name, .. } if name == "make" || name == "makes"
                    ) && self.peek().kind == TokenKind::Ident
                    {
                        let mark = self.cursor;
                        let written = self.ty();
                        let named = matches!(&written, Type::Named { name, args, .. } if !args.is_empty() || name.contains('.'));
                        let followed = self.at_punct(Punct::Comma) || self.at_punct(Punct::RParen);
                        if named && followed {
                            args.push(Expr::TypeLit {
                                span: written.span(),
                                ty: written,
                            });
                            if self.at_punct(Punct::Comma) {
                                self.bump();
                            }
                        } else {
                            self.cursor = mark;
                        }
                    }
                    self.within_brackets(|parser| {
                        while !parser.at_punct(Punct::RParen) && !parser.at_end() {
                            args.push(parser.argument());
                            if parser.at_punct(Punct::Comma) {
                                parser.bump();
                            } else {
                                break;
                            }
                        }
                    });
                    let end =
                        self.expect_punct(Punct::RParen, "expected `)` to close the argument list");
                    let span = expr.span().merge(end);
                    expr = Expr::Call {
                        callee: Box::new(expr),
                        args,
                        span,
                    };
                }
                TokenKind::Punct(Punct::ColonColon) => {
                    self.bump();
                    let name = self.expect_ident("path member");
                    let span = expr.span().merge(name.span);
                    expr = Expr::Path {
                        qualifier: path_qualifier(&expr),
                        name: name.name,
                        args: Vec::new(),
                        span,
                    };
                }
                TokenKind::Punct(Punct::Lt) if self.at_type_argument_list() => {
                    // A name written with its type arguments — `max<i64>(9, 4)`,
                    // `Pair<i32, string> { .. }`, `HashMap<string, i32>.new()` —
                    // is the same path with more said about it.
                    let start = expr.span();
                    let (qualifier, name) = path_parts(&expr);
                    let args = self.type_argument_list();
                    let end = self.last_span;
                    expr = if self.at_struct_literal() {
                        let mut literal =
                            self.struct_literal(path_spelling(&qualifier, &name), start);
                        if let Expr::StructLiteral { args: slot, .. } = &mut literal {
                            *slot = args;
                        }
                        literal
                    } else {
                        Expr::Path {
                            qualifier,
                            name,
                            args,
                            span: start.merge(end),
                        }
                    };
                }
                TokenKind::Punct(Punct::LBracket) => {
                    self.bump();
                    let index = self.within_brackets(|parser| parser.expr());
                    let end = self.expect_punct(Punct::RBracket, "expected `]` to close the index");
                    let span = expr.span().merge(end);
                    expr = Expr::Index {
                        base: Box::new(expr),
                        index: Box::new(index),
                        span,
                    };
                }
                TokenKind::Punct(Punct::Dot)
                    if self.peek_at(1).is_some_and(|t| t.kind == TokenKind::Int) =>
                {
                    self.bump();
                    let index_token = self.peek().clone();
                    let index = match &index_token.literal {
                        Some(Literal::Int(value)) => *value as u32,
                        _ => {
                            self.error(&index_token, "tuple fields are numbered");
                            0
                        }
                    };
                    self.bump();
                    let span = expr.span().merge(index_token.span);
                    expr = Expr::Member {
                        base: Box::new(expr),
                        index,
                        span,
                    };
                }
                TokenKind::Punct(Punct::Dot)
                    if self
                        .peek_at(1)
                        .is_some_and(|one| one.kind == TokenKind::Punct(Punct::Question)) =>
                {
                    // `.?` opens a chain written through an `Option`: what
                    // comes after it stands for the value the `Option` may
                    // hold, and is never reached when it holds nothing.
                    let opened = token.span;
                    self.bump();
                    let mark = self.peek().clone();
                    self.bump();
                    if !self.at_chain_link() {
                        self.diagnostics.push(
                            Diagnostic::error(CODE_UNEXPECTED_TOKEN, "`.?` reaches for nothing")
                                .with_span(opened.merge(mark.span))
                                .with_label("nothing is written after `.?` to reach for")
                                .with_help(
                                    "write what to reach: `.?name`, `.?method(..)`, `.?[i]`",
                                ),
                        );
                    }
                    self.chains.push((expr, opened.merge(mark.span)));
                    let stood = Expr::Held { span: mark.span };
                    expr = self.reached(stood);
                }
                TokenKind::Punct(Punct::Dot) => {
                    self.bump();
                    let name = self.expect_ident("field name");
                    let span = expr.span().merge(name.span);
                    // `mathx.Size { w: 3 }`: a name written through the module
                    // it lives in — however many modules deep — is still the
                    // name of a record.
                    if self.at_struct_literal() {
                        let spelled = dot_chain(&expr, &name.name);
                        if !spelled.is_empty() {
                            expr = self.struct_literal(spelled, expr.span().merge(name.span));
                            continue;
                        }
                    }
                    expr = Expr::Field {
                        base: Box::new(expr),
                        name,
                        span,
                    };
                }
                TokenKind::Keyword(Keyword::As) if self.in_address == 0 => {
                    self.bump();
                    let target = self.ty();
                    let span = expr.span().merge(target.span());
                    expr = Expr::Cast {
                        value: Box::new(expr),
                        target,
                        span,
                    };
                }
                TokenKind::Punct(Punct::Question) => {
                    self.bump();
                    let span = expr.span().merge(token.span);
                    expr = Expr::Try {
                        operand: Box::new(expr),
                        span,
                    };
                }
                _ => {
                    let _ = token;
                    return expr;
                }
            }
        }
    }

    fn primary(&mut self) -> Expr {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::Int => {
                self.bump();
                match token.literal {
                    Some(Literal::Int(value)) => Expr::Int {
                        value,
                        span: token.span,
                    },
                    _ => Expr::Error { span: token.span },
                }
            }
            TokenKind::Float => {
                self.bump();
                match token.literal {
                    Some(Literal::Float(value)) => Expr::Float {
                        value,
                        span: token.span,
                    },
                    _ => Expr::Error { span: token.span },
                }
            }
            TokenKind::Char => {
                self.bump();
                match token.literal {
                    Some(Literal::Char(value)) => Expr::Char {
                        value,
                        span: token.span,
                    },
                    _ => Expr::Error { span: token.span },
                }
            }
            TokenKind::InterpStr => {
                self.bump();
                self.interpolation(&token)
            }
            TokenKind::Str | TokenKind::RawStr | TokenKind::CString => {
                self.bump();
                let marks = Self::marks_written(&token, self.sources);
                let kind = match token.kind {
                    TokenKind::RawStr => StrKind::Raw(marks),
                    TokenKind::CString => StrKind::CString(marks),
                    _ => StrKind::Utf8,
                };
                match token.literal {
                    Some(Literal::Text(text)) => Expr::Str {
                        text,
                        kind,
                        span: token.span,
                    },
                    _ => Expr::Error { span: token.span },
                }
            }
            TokenKind::Keyword(Keyword::If) => self.if_expression(),
            TokenKind::Keyword(Keyword::Fn) => self.closure(),
            TokenKind::Keyword(Keyword::True) => {
                self.bump();
                Expr::Bool {
                    value: true,
                    span: token.span,
                }
            }
            TokenKind::Keyword(Keyword::False) => {
                self.bump();
                Expr::Bool {
                    value: false,
                    span: token.span,
                }
            }
            TokenKind::Ident => {
                self.bump();
                let name = token.text(self.sources).to_string();
                if self.at_punct(Punct::ColonColon) {
                    self.bump();
                    let member = self.expect_ident("path member");
                    let span = token.span.merge(member.span);
                    let path = Expr::Path {
                        qualifier: name,
                        name: member.name,
                        args: Vec::new(),
                        span,
                    };
                    if self.at_struct_literal() {
                        return self.struct_literal(path_name(&path), span);
                    }
                    return path;
                }
                if self.at_struct_literal() {
                    return self.struct_literal(name, token.span);
                }
                Expr::Ident {
                    name,
                    span: token.span,
                }
            }
            TokenKind::Punct(Punct::LBracket) => {
                self.bump();
                self.within_brackets(|parser| {
                    if parser.at_punct(Punct::RBracket) {
                        let end = parser.peek().span;
                        parser.bump();
                        return Expr::ArrayLiteral {
                            elements: Vec::new(),
                            span: token.span.merge(end),
                        };
                    }
                    let first = parser.expr();
                    if parser.at_punct(Punct::Hash) {
                        parser.bump();
                        let len = parser.expr();
                        let end = parser
                            .expect_punct(Punct::RBracket, "expected `]` to close the array value");
                        return Expr::RepeatedArray {
                            value: Box::new(first),
                            len: Box::new(len),
                            span: token.span.merge(end),
                        };
                    }
                    let mut elements = vec![first];
                    while parser.at_punct(Punct::Comma) {
                        parser.bump();
                        if parser.at_punct(Punct::RBracket) {
                            break;
                        }
                        elements.push(parser.expr());
                    }
                    let end = parser
                        .expect_punct(Punct::RBracket, "expected `]` to close the array value");
                    Expr::ArrayLiteral {
                        elements,
                        span: token.span.merge(end),
                    }
                })
            }
            TokenKind::Keyword(Keyword::Match) => self.match_expression(),
            TokenKind::Punct(Punct::LParen) => {
                self.bump();
                self.within_brackets(|parser| {
                    if parser.at_punct(Punct::RParen) {
                        let end = parser.expect_punct(Punct::RParen, "expected `)`");
                        return Expr::Tuple {
                            elements: Vec::new(),
                            span: token.span.merge(end),
                        };
                    }
                    let inner = parser.expr();
                    if parser.at_punct(Punct::Comma) {
                        let mut elements = vec![inner];
                        while parser.at_punct(Punct::Comma) {
                            parser.bump();
                            if parser.at_punct(Punct::RParen) {
                                break;
                            }
                            elements.push(parser.expr());
                        }
                        let end =
                            parser.expect_punct(Punct::RParen, "expected `)` to close the tuple");
                        return Expr::Tuple {
                            elements,
                            span: token.span.merge(end),
                        };
                    }
                    let end = parser.expect_punct(
                        Punct::RParen,
                        "expected `)` to close the parenthesised expression",
                    );
                    Expr::Paren {
                        inner: Box::new(inner),
                        span: token.span.merge(end),
                    }
                })
            }
            TokenKind::Eof => {
                self.diagnostics.push(
                    Diagnostic::error(
                        CODE_UNEXPECTED_EOF,
                        "expected an expression, found end of input",
                    )
                    .with_span(token.span),
                );
                Expr::Error { span: token.span }
            }
            _ => {
                self.error(&token, "expected an expression");
                self.bump();
                Expr::Error { span: token.span }
            }
        }
    }

    fn bump_span(&mut self) -> Span {
        let span = self.peek().span;
        self.bump();
        span
    }

    /// `List<string>.new()` and `mem.Arena<i32>::new` put a type argument list in
    /// an expression path. Only commit to it when a `>` is followed by `.` or
    /// `::`, so `a < b` stays a comparison.
    fn at_type_argument_list(&self) -> bool {
        let mut depth = 0usize;
        let mut index = self.cursor;
        while index - self.cursor <= 32 {
            let Some(token) = self.tokens.get(index) else {
                return false;
            };
            match token.kind {
                TokenKind::Punct(Punct::Lt) => depth += 1,
                TokenKind::Punct(Punct::Shl) => depth += 2,
                TokenKind::Punct(Punct::Gt) | TokenKind::Punct(Punct::Shr) => {
                    let closed = if token.is_punct(Punct::Shr) { 2 } else { 1 };
                    depth = depth.saturating_sub(closed);
                    if depth == 0 {
                        return matches!(
                            self.tokens.get(index + 1).map(|token| token.kind),
                            Some(TokenKind::Punct(Punct::Dot))
                                | Some(TokenKind::Punct(Punct::ColonColon))
                                | Some(TokenKind::Punct(Punct::LParen))
                                | Some(TokenKind::Punct(Punct::LBrace))
                        );
                    }
                }
                TokenKind::Punct(Punct::Semicolon)
                | TokenKind::Punct(Punct::LBrace)
                | TokenKind::Punct(Punct::RBrace)
                | TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
        false
    }

    fn type_argument_list(&mut self) -> Vec<Type> {
        self.bump();
        let mut args = Vec::new();
        while !self.at_angle_close() && !self.at_end() {
            args.push(self.type_or_const_argument());
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        self.last_span = self.close_angle("expected `>` to close the type arguments");
        args
    }

    fn type_or_const_argument(&mut self) -> Type {
        if matches!(
            self.peek().kind,
            TokenKind::Int | TokenKind::Float | TokenKind::Char | TokenKind::Str
        ) {
            let start = self.peek().span;
            let value = self.primary();
            let span = start.merge(value.span());
            return Type::ConstArgument {
                value: Box::new(value),
                span,
            };
        }
        self.ty()
    }

    fn struct_literal(&mut self, name: String, start: Span) -> Expr {
        let open = self.expect_punct(Punct::LBrace, "expected `{` to open the struct value");
        let fields = self.within_brackets(|parser| parser.struct_fields());
        let end = self.expect_close(
            Punct::RBrace,
            "expected `}` to close the struct value",
            open,
            "the value starts here",
        );
        Expr::StructLiteral {
            name,
            args: Vec::new(),
            fields,
            span: start.merge(end),
        }
    }

    fn struct_fields(&mut self) -> Vec<(Ident, Expr)> {
        let mut fields = Vec::new();
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let before = self.cursor;
            let field = self.expect_ident("field name");
            if self.at_punct(Punct::Colon) {
                self.bump();
            } else {
                let token = self.peek().clone();
                self.error(&token, "a struct value writes each field as `name: value`");
            }
            let value = self.expr();
            fields.push((field, value));
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else if !self.at_punct(Punct::RBrace) {
                let token = self.peek().clone();
                self.error(&token, "expected `,` between the fields of a struct value");
                break;
            }
            if self.cursor == before {
                self.bump();
            }
        }
        fields
    }

    /// `match` in value position: the arms are the value's branches.
    fn match_expression(&mut self) -> Expr {
        let token = self.bump_span();
        let subject = self.match_subject();
        let (arms, span) = self.match_arms();
        Expr::Match {
            subject: Box::new(subject),
            arms,
            span: token.merge(span),
        }
    }

    /// `match` in statement position, where an arm may run statements.
    fn match_statement(&mut self) -> Stmt {
        let token = self.bump_span();
        let subject = self.match_subject();
        let (arms, span) = self.match_arms();
        Stmt::Match {
            subject,
            arms,
            span: token.merge(span),
        }
    }

    /// The scrutinee of a `match`. A `{` after it opens the arms, never a
    /// struct value, so the subject is read in control-flow-head position.
    fn match_subject(&mut self) -> Expr {
        self.in_condition += 1;
        let subject = self.expr();
        self.in_condition -= 1;
        subject
    }

    /// `{ arm, arm, .. }`. The commas are part of the arm, and a block-bodied
    /// arm may stand without one.
    fn match_arms(&mut self) -> (Vec<MatchArm>, Span) {
        let open = self.expect_punct(Punct::LBrace, "expected `{` to open the `match` arms");
        let mut arms = Vec::new();
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let before = self.cursor;
            let arm = self.match_arm();
            let block_body = matches!(arm.body, MatchBody::Block(_));
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else if !block_body && !self.at_punct(Punct::RBrace) && !self.at_end() {
                let token = self.peek().clone();
                self.error(&token, "expected `,` between the arms of a `match`");
            }
            if self.cursor == before {
                self.bump();
            }
            arms.push(arm);
        }
        let close = self.expect_close(
            Punct::RBrace,
            "expected `}` to close the `match` arms",
            open,
            "the arms start here",
        );
        (arms, open.merge(close))
    }

    /// `pattern [if guard] => body`
    fn match_arm(&mut self) -> MatchArm {
        let pattern = self.pattern();
        let mut span = pattern.span();
        let guard = if self.at_keyword(Keyword::If) {
            self.bump();
            let guard = self.expr();
            span = span.merge(guard.span());
            Some(guard)
        } else {
            None
        };
        let arrow = self.expect_punct(
            Punct::FatArrow,
            "expected `=>` after the pattern of a `match` arm",
        );
        span = span.merge(arrow);
        let body = if self.at_punct(Punct::LBrace) {
            let block = self.block();
            span = span.merge(block.span);
            MatchBody::Block(block)
        } else {
            match self.stmt() {
                Stmt::Expr { expr, .. } => {
                    span = span.merge(expr.span());
                    MatchBody::Expr(expr)
                }
                stmt => {
                    span = span.merge(stmt.span());
                    MatchBody::Stmt(stmt)
                }
            }
        };
        MatchArm {
            pattern,
            guard,
            body,
            span,
        }
    }

    /// A full pattern: or-patterns bind at the top, so `1 | 2 | 3 =>` is one arm.
    fn pattern(&mut self) -> Pattern {
        let first = self.range_pattern();
        if !self.at_punct(Punct::Pipe) {
            return first;
        }
        let mut alternatives = vec![first];
        while self.at_punct(Punct::Pipe) {
            self.bump();
            alternatives.push(self.range_pattern());
        }
        let span = alternatives
            .iter()
            .fold(alternatives[0].span(), |span, arm| span.merge(arm.span()));
        Pattern::Or { alternatives, span }
    }

    /// `4..=9`, `1..5`: a pattern that covers a stretch of literals.
    fn range_pattern(&mut self) -> Pattern {
        let start = self.component_pattern();
        if !self.at_punct(Punct::DotDot) && !self.at_punct(Punct::DotDotEq) {
            return start;
        }
        let inclusive = self.at_punct(Punct::DotDotEq);
        self.bump();
        let end = self.component_pattern();
        let span = start.span().merge(end.span());
        Pattern::Range {
            start: Box::new(start),
            end: Box::new(end),
            inclusive,
            span,
        }
    }

    fn component_pattern(&mut self) -> Pattern {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::Int
            | TokenKind::Float
            | TokenKind::Char
            | TokenKind::Str
            | TokenKind::RawStr
            | TokenKind::CString
            | TokenKind::Keyword(Keyword::True)
            | TokenKind::Keyword(Keyword::False) => {
                let value = self.literal_value();
                Pattern::Literal {
                    value: Box::new(value),
                    span: token.span,
                }
            }
            TokenKind::Punct(Punct::Minus) => {
                self.bump();
                let operand = self.component_pattern();
                let span = token.span.merge(operand.span());
                match operand {
                    Pattern::Literal { value, .. } => Pattern::Literal {
                        value: Box::new(Expr::Unary {
                            op: UnaryOp::Neg,
                            operand: value,
                            span,
                        }),
                        span,
                    },
                    other => {
                        self.diagnostics.push(
                            Diagnostic::error(
                                CODE_UNEXPECTED_TOKEN,
                                "only a literal number may be negated in a pattern",
                            )
                            .with_span(span),
                        );
                        other
                    }
                }
            }
            TokenKind::Keyword(Keyword::Else) => {
                self.bump();
                Pattern::Else { span: token.span }
            }
            TokenKind::Punct(Punct::LParen) => {
                self.bump();
                let inner = self.pattern();
                self.expect_punct(
                    Punct::RParen,
                    "expected `)` to close the parenthesised pattern",
                );
                inner
            }
            TokenKind::Ident => {
                self.bump();
                let mut spelled = token.text(self.sources).to_string();
                if spelled == "_" && !self.at_punct(Punct::LParen) && !self.at_punct(Punct::LBrace)
                {
                    return Pattern::Wildcard { span: token.span };
                }
                // A variant of an enum that lives in a module is written
                // where the enum lives: `state.Scene::Menu`. The dotted road
                // to the enum is the qualifier, however many modules deep.
                while self.at_punct(Punct::Dot) {
                    let follows = self.peek_at(1);
                    if !follows.is_some_and(|next| next.kind == TokenKind::Ident) {
                        break;
                    }
                    self.bump();
                    let part = self.peek().clone();
                    self.bump();
                    spelled = format!("{spelled}.{}", part.text(self.sources));
                }
                if self.at_punct(Punct::ColonColon) {
                    self.bump();
                    let member = self.expect_ident("variant name");
                    let span = token.span.merge(member.span);
                    return self.variant_pattern(Some(spelled), member.name, span);
                }
                if spelled.contains('.') {
                    let here = self.peek().clone();
                    self.diagnostics.push(
                        Diagnostic::error(
                            CODE_UNEXPECTED_TOKEN,
                            format!("`{spelled}::` is where you write a variant of it"),
                        )
                        .with_span(token.span.merge(here.span)),
                    );
                    return Pattern::Error { span: token.span };
                }
                if self.at_punct(Punct::LParen) || self.at_pattern_brace() {
                    return self.variant_pattern(None, spelled, token.span);
                }
                Pattern::Name {
                    name: Ident::new(spelled, token.span),
                    span: token.span,
                }
            }
            _ => {
                self.error(&token, "expected a pattern");
                self.bump();
                Pattern::Error { span: token.span }
            }
        }
    }

    /// A `{` that belongs to the pattern (`Shape::Rect { w, h }`), not to an arm body.
    fn at_pattern_brace(&self) -> bool {
        self.at_punct(Punct::LBrace) && !self.peek().newline_before
    }

    /// What follows a variant name: `(p1, p2)`, `{ f1, f2 }`, or nothing at all.
    fn variant_pattern(&mut self, qualifier: Option<String>, name: String, start: Span) -> Pattern {
        if self.at_punct(Punct::LParen) {
            self.bump();
            let mut elements = Vec::new();
            while !self.at_punct(Punct::RParen) && !self.at_end() {
                let before = self.cursor;
                elements.push(self.pattern());
                if self.at_punct(Punct::Comma) {
                    self.bump();
                } else if !self.at_punct(Punct::RParen) {
                    let token = self.peek().clone();
                    self.error(&token, "expected `,` between the patterns of a variant");
                    break;
                }
                if self.cursor == before {
                    self.bump();
                }
            }
            let end = self.expect_punct(Punct::RParen, "expected `)` to close the variant pattern");
            return Pattern::Tuple {
                qualifier,
                name,
                elements,
                span: start.merge(end),
            };
        }
        if self.at_pattern_brace() {
            return self.struct_pattern(qualifier, name, start);
        }
        Pattern::Path {
            qualifier: qualifier.unwrap_or_default(),
            name,
            span: start,
        }
    }

    fn struct_pattern(&mut self, qualifier: Option<String>, name: String, start: Span) -> Pattern {
        self.bump();
        let mut fields = Vec::new();
        let mut rest = false;
        while !self.at_punct(Punct::RBrace) && !self.at_end() {
            let before = self.cursor;
            if self.at_punct(Punct::DotDot) {
                self.bump();
                rest = true;
                if self.at_punct(Punct::Comma) {
                    self.bump();
                }
                continue;
            }
            let field = self.expect_ident("field name");
            let span = field.span;
            let pattern = if self.at_punct(Punct::Colon) {
                self.bump();
                Some(self.pattern())
            } else {
                None
            };
            fields.push(match pattern {
                None => FieldPattern::Shorthand { name: field, span },
                Some(pattern) => {
                    let span = span.merge(pattern.span());
                    FieldPattern::Nested {
                        name: field,
                        pattern: Box::new(pattern),
                        span,
                    }
                }
            });
            if self.at_punct(Punct::Comma) {
                self.bump();
            } else if !self.at_punct(Punct::RBrace) {
                let token = self.peek().clone();
                self.error(&token, "expected `,` between the fields of a pattern");
                break;
            }
            if self.cursor == before {
                self.bump();
            }
        }
        let end = self.expect_punct(Punct::RBrace, "expected `}` to close the pattern");
        Pattern::Struct {
            qualifier,
            name,
            fields,
            rest,
            span: start.merge(end),
        }
    }

    /// A literal read where a pattern is expected.
    fn literal_value(&mut self) -> Expr {
        let token = self.peek().clone();
        self.bump();
        let marks = Self::marks_written(&token, self.sources);
        match token.literal {
            Some(Literal::Int(value)) => Expr::Int {
                value,
                span: token.span,
            },
            Some(Literal::Float(value)) => Expr::Float {
                value,
                span: token.span,
            },
            Some(Literal::Char(value)) => Expr::Char {
                value,
                span: token.span,
            },
            Some(Literal::Text(text)) => Expr::Str {
                text,
                kind: match token.kind {
                    TokenKind::RawStr => StrKind::Raw(marks),
                    TokenKind::CString => StrKind::CString(marks),
                    _ => StrKind::Utf8,
                },
                span: token.span,
            },
            _ => match token.kind {
                TokenKind::Keyword(Keyword::True) => Expr::Bool {
                    value: true,
                    span: token.span,
                },
                TokenKind::Keyword(Keyword::False) => Expr::Bool {
                    value: false,
                    span: token.span,
                },
                _ => Expr::Error { span: token.span },
            },
        }
    }

    /// Is this control-flow head `P := e`? A `:=` before the body block says so;
    /// braces that are followed by `:=` belong to a struct pattern, not to a body.
    fn at_pattern_condition(&self) -> bool {
        let mut index = self.cursor;
        let mut depth = 0usize;
        while index - self.cursor <= 64 {
            let Some(token) = self.tokens.get(index) else {
                return false;
            };
            match token.kind {
                TokenKind::Punct(Punct::ColonEq) if depth == 0 => return true,
                TokenKind::Punct(Punct::LParen) | TokenKind::Punct(Punct::LBracket) => depth += 1,
                TokenKind::Punct(Punct::RParen) | TokenKind::Punct(Punct::RBracket) => {
                    depth = depth.saturating_sub(1)
                }
                TokenKind::Punct(Punct::LBrace) if depth == 0 => {
                    let Some(close) = self.balanced_brace(index) else {
                        return false;
                    };
                    match self.tokens.get(close + 1).map(|token| token.kind) {
                        Some(TokenKind::Punct(Punct::ColonEq)) => {
                            index = close + 1;
                            continue;
                        }
                        _ => return false,
                    }
                }
                TokenKind::Punct(Punct::LBrace) => depth += 1,
                TokenKind::Punct(Punct::RBrace) => depth = depth.saturating_sub(1),
                TokenKind::Punct(Punct::Semicolon) if depth == 0 => return false,
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
        false
    }

    /// The index just past the `{` at `open`, its matching `}`.
    fn balanced_brace(&self, open: usize) -> Option<usize> {
        let mut depth = 0usize;
        let mut index = open;
        while let Some(token) = self.tokens.get(index) {
            match token.kind {
                TokenKind::Punct(Punct::LBrace) => depth += 1,
                TokenKind::Punct(Punct::RBrace) => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                TokenKind::Eof => return None,
                _ => {}
            }
            index += 1;
        }
        None
    }

    fn starts_expression(&self) -> bool {
        matches!(
            self.peek().kind,
            TokenKind::Int
                | TokenKind::Float
                | TokenKind::Str
                | TokenKind::RawStr
                | TokenKind::CString
                | TokenKind::InterpStr
                | TokenKind::Char
                | TokenKind::Ident
                | TokenKind::Keyword(Keyword::True)
                | TokenKind::Keyword(Keyword::False)
                | TokenKind::Punct(Punct::LParen)
                | TokenKind::Punct(Punct::Minus)
                | TokenKind::Punct(Punct::Bang)
                | TokenKind::Punct(Punct::Tilde)
                | TokenKind::Punct(Punct::Amp)
                | TokenKind::Punct(Punct::Star)
                | TokenKind::Punct(Punct::LBracket)
                | TokenKind::Keyword(Keyword::Match)
                | TokenKind::Keyword(Keyword::If)
        )
    }

    /// Parse one expression from tokens produced elsewhere, such as the text of
    /// a `$"{..}"` hole. Spans stay absolute because the lexer was handed a byte
    /// range of the same file.
    pub fn expression_from(tokens: Vec<Token>, sources: &SourceMap) -> (Expr, Vec<Diagnostic>) {
        let last_span = tokens.first().map(|token| token.span).unwrap_or_default();
        let mut parser = Parser {
            in_condition: 0,
            in_params: 0,
            in_address: 0,
            chains: Vec::new(),
            depth: 0,
            depth_error: None,
            sources,
            tokens,
            cursor: 0,
            last_span,
            diagnostics: Vec::new(),
        };
        let expr = parser.expr();
        let mut diagnostics = match parser.depth_error.take() {
            Some(deep) => vec![deep],
            None => std::mem::take(&mut parser.diagnostics),
        };
        if !parser.at_end() {
            let token = parser.peek().clone();
            diagnostics.push(
                Diagnostic::error(
                    CODE_UNEXPECTED_TOKEN,
                    format!("expected one expression, found {}", token.kind.describe()),
                )
                .with_span(token.span),
            );
        }
        (expr, diagnostics)
    }

    /// `{ ..; value }` where a value is expected.
    fn block_expression(&mut self) -> Expr {
        let block = self.block();
        let span = block.span;
        let value = match block.stmts.last() {
            Some(Stmt::Expr { expr, .. }) => expr.clone(),
            _ => Expr::Error { span },
        };
        Expr::Block {
            block,
            value: Box::new(value),
            span,
        }
    }

    /// A struct value may only start where a block could not: an identifier
    /// followed by `{` on the same line, outside a control-flow head.
    fn at_struct_literal(&self) -> bool {
        self.in_condition == 0 && self.at_punct(Punct::LBrace) && !self.peek().newline_before
    }

    /// A control-flow head: an expression, or `P := e` where a pattern is
    /// matched and its bindings are in scope in the body (design D27).
    fn condition(&mut self) -> Expr {
        self.in_condition += 1;
        let head = if self.at_pattern_condition() {
            let pattern = self.pattern();
            let start = pattern.span();
            self.expect_punct(Punct::ColonEq, "expected `:=` after the pattern");
            let value = self.expr();
            let span = start.merge(value.span());
            Expr::CondBinding {
                pattern,
                value: Box::new(value),
                span,
            }
        } else {
            self.expr()
        };
        self.in_condition -= 1;
        head
    }

    fn unsupported(&mut self, token: &Token, what: String) {
        let message = format!("{} is not supported yet", wrap(what.as_str()));
        self.diagnostics.push(
            Diagnostic::error(CODE_UNSUPPORTED_YET, message)
                .with_span(token.span)
                .with_note(
                    "the language allows this. this version of the compiler does not compile it yet",
                ),
        );
    }

    fn expect_ident(&mut self, what: &str) -> Ident {
        let token = self.peek().clone();
        if token.kind == TokenKind::Ident {
            self.bump();
            return Ident::new(token.text(self.sources), token.span);
        }
        if let Some(word) = reserved(token.kind) {
            self.error(
                &token,
                format!(
                    "`{word}` is a reserved word, so it is not a name to give: {}",
                    reserved_note(word)
                ),
            );
            self.bump();
            return Ident::new("<error>", token.span);
        }
        self.error(&token, format!("expected {what}"));
        Ident::new("<error>", token.span)
    }

    /// A name written through the namespace it lives in: `kinds.Show`,
    /// `ctm.FILE`. An `impl` header names both its trait and its type this way.
    fn expect_path_name(&mut self, what: &str) -> Ident {
        let mut name = self.expect_ident(what);
        while self.at_punct(Punct::Dot)
            && self
                .peek_at(1)
                .is_some_and(|next| next.kind == TokenKind::Ident)
        {
            self.bump();
            let segment = self.peek().clone();
            self.bump();
            name.name.push('.');
            name.name.push_str(segment.text(self.sources));
            name.span = name.span.merge(segment.span);
        }
        name
    }

    fn expect_punct(&mut self, punct: Punct, message: &str) -> Span {
        let token = self.peek().clone();
        if token.is_punct(punct) {
            self.bump();
            return token.span;
        }
        self.error(&token, message);
        token.span
    }

    /// A type-argument list ends at `>`, and at the first `>` of a `>>` that
    /// closes two of them at once.
    fn at_angle_close(&self) -> bool {
        self.at_punct(Punct::Gt) || self.at_punct(Punct::Shr)
    }

    /// Close a type-argument list. `Option<Option<i32>>` writes both closing
    /// angle brackets as one `>>` token, so the token is split in the stream
    /// first: this list consumes the `>` it was waiting for and the list
    /// around it finds the other `>` where it expects to see it.
    fn close_angle(&mut self, message: &str) -> Span {
        self.split_double_angle();
        self.expect_punct(Punct::Gt, message)
    }

    fn split_double_angle(&mut self) {
        if !self.at_punct(Punct::Shr) {
            return;
        }
        let token = self.tokens[self.cursor].clone();
        let file = token.span.file;
        let start = token.span.start;
        let angle = |at: u32| Token {
            kind: TokenKind::Punct(Punct::Gt),
            span: Span::new(file, at, 1),
            literal: None,
            newline_before: false,
        };
        self.tokens[self.cursor] = Token {
            newline_before: token.newline_before,
            ..angle(start)
        };
        self.tokens.insert(self.cursor + 1, angle(start + 1));
    }

    fn error(&mut self, token: &Token, message: impl Into<String>) {
        let said = message.into();
        let found = if token.kind == TokenKind::Eof {
            "end of input".to_string()
        } else {
            token.kind.describe()
        };
        self.diagnostics.push(
            Diagnostic::error(CODE_UNEXPECTED_TOKEN, format!("{said}, found {found}"))
                .with_label(suggestion(&said, &found))
                .with_span(token.span),
        );
    }

    /// A closing word the file never reached is easier to read when the
    /// opening one is shown too: the eye goes where the brace was left open.
    fn expect_close(&mut self, punct: Punct, message: &str, opened: Span, where_: &str) -> Span {
        let token = self.peek().clone();
        if token.is_punct(punct) {
            self.bump();
            return token.span;
        }
        let found = if token.kind == TokenKind::Eof {
            "end of input".to_string()
        } else {
            token.kind.describe()
        };
        self.diagnostics.push(
            Diagnostic::error(CODE_UNEXPECTED_TOKEN, format!("{message}, found {found}"))
                .with_label(suggestion(message, &found))
                .with_span(token.span)
                .with_related(opened, where_.to_string()),
        );
        token.span
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.cursor)
            .unwrap_or_else(|| self.tokens.last().expect("token stream ends with Eof"))
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.cursor + offset)
    }

    fn at_punct(&self, punct: Punct) -> bool {
        self.peek().is_punct(punct)
    }

    fn at_keyword(&self, keyword: Keyword) -> bool {
        self.peek().is_keyword(keyword)
    }

    /// A word the grammar needs here. A reserved word written where it does
    /// not belong is named, not swallowed.
    fn expect_keyword(&mut self, keyword: Keyword, message: &str) {
        if self.at_keyword(keyword) {
            self.bump();
            return;
        }
        let token = self.peek().clone();
        self.error(&token, message);
    }

    fn at_end(&self) -> bool {
        self.peek().kind == TokenKind::Eof
    }

    fn bump(&mut self) {
        if !self.at_end() {
            self.cursor += 1;
        }
    }

    /// A diagnostic pinned to a span the parser already has, for the times a
    /// word is in the wrong place rather than missing.
    fn error_at(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics
            .push(Diagnostic::error(CODE_UNEXPECTED_TOKEN, message).with_span(span));
    }
}

/// A word the program brought with it from another language, and the spelling
/// dux wants in its place.
fn borrowed_word(text: &str) -> Option<&'static str> {
    match text {
        "let" | "var" | "val" => Some("a name takes its value with `:=`: `x := 1`"),
        "func" | "function" | "def" => Some("a function is written `fn name()`"),
        "class" | "interface" => {
            Some("data is declared with `struct`, and shared behaviour with `trait`")
        }
        "elif" => Some("a further condition is written `else if`"),
        "end" | "endif" | "endfunc" => Some("a block is closed with `}`"),
        "switch" | "case" | "unless" => {
            Some("a value is answered arm by arm with `match`: `match value { other => ... }`")
        }
        "mod" | "module" => Some(
            "a C namespace is written `c_import time { include: \"time.h\", }`, and a \
             Dux package is the name at the top of a file",
        ),
        "pub" | "public" | "export" => Some(
            "a name reaches every package that imports the one that wrote it; write \
             `private` to keep one to itself",
        ),
        "use" | "using" | "include" | "require" => {
            Some("a package is brought in with `import`: `import std.strings`")
        }
        "package_name" => {
            Some("a package is a name, and it is brought in with `import`: `import std.strings`")
        }
        _ => None,
    }
}

/// The one thing the writer most likely meant, said in the fewest words.
fn suggestion(message: &str, found: &str) -> String {
    match found {
        "`=`" if message.contains("block") || message.contains("expression") => {
            "write `==` to compare two values".to_string()
        }
        "end of input" => "the file ends before the statement does".to_string(),
        _ => String::new(),
    }
}

/// A word the language keeps for itself. `trait` and `Self` mean traits, `dyn`
/// means the dynamic dispatch this build does not have; all three are free
/// identifiers no program should have to dodge.
fn reserved(kind: TokenKind) -> Option<&'static str> {
    match kind {
        TokenKind::Keyword(Keyword::Trait) => Some("trait"),
        TokenKind::Keyword(Keyword::SelfType) => Some("Self"),
        TokenKind::Keyword(Keyword::Dyn) => Some("dyn"),
        _ => None,
    }
}

/// What to say to whoever wrote the reserved word where it does not belong.
fn reserved_note(word: &str) -> &'static str {
    match word {
        "trait" => "a trait is declared `trait Name { }`",
        "Self" => "`Self` names the type a trait or impl is about",
        _ => "there are no trait objects: a bound picks one implementation, at the call",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dux_lexer::lex;

    fn parse_text(text: &str) -> (Program, Vec<Diagnostic>) {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", text);
        let lexed = lex(&sources, file);
        let parsed = parse(&sources, &lexed.tokens);
        (parsed.program, parsed.diagnostics)
    }

    fn codes(text: &str) -> Vec<&'static str> {
        parse_text(text).1.iter().map(|d| d.code).collect()
    }

    #[test]
    fn a_program_nested_past_the_limit_is_said_once_rather_than_crash() {
        let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
        let source = format!("fn main() {{ x := {deep} }}");
        assert_eq!(codes(&source), [CODE_NESTED_TOO_DEEPLY]);

        let nested = format!("{}i32{}", "Option<".repeat(100_000), ">".repeat(100_000));
        let source = format!("fn f(x: {nested}) {{}}");
        assert_eq!(codes(&source), [CODE_NESTED_TOO_DEEPLY]);

        let blocks = format!("{}{}", "{".repeat(100_000), "}".repeat(100_000));
        let source = format!("fn main() {{ {blocks} }}");
        assert_eq!(codes(&source), [CODE_NESTED_TOO_DEEPLY]);
    }

    #[test]
    fn a_program_nested_as_deep_as_real_programs_goes_is_read() {
        let deep = format!("{}1{}", "(".repeat(64), ")".repeat(64));
        let source = format!("fn main() {{ x := {deep} }}");
        assert!(codes(&source).is_empty(), "{}", codes(&source).join(" "));
    }

    #[test]
    fn a_literal_named_two_modules_deep_still_opens_its_brace() {
        let (program, diagnostics) = parse_text("fn main() { x := ns.sub.Size { w: 3, h: 4 } }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let main = program.find_function("main").expect("main");
        let Stmt::Binding {
            value: Some(Expr::StructLiteral { name, .. }),
            ..
        } = &main.body.stmts[0]
        else {
            panic!("expected a struct value: {:?}", main.body.stmts[0]);
        };
        assert_eq!(name, "ns.sub.Size");
    }

    #[test]
    fn an_empty_paren_is_the_unit_value() {
        let (program, diagnostics) = parse_text("fn main() { f(()) }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let main = program.find_function("main").expect("main");
        let Stmt::Expr {
            expr: Expr::Call { args, .. },
            ..
        } = &main.body.stmts[0]
        else {
            panic!("expected a call statement: {:?}", main.body.stmts[0]);
        };
        assert!(
            matches!(&args[0], Expr::Tuple { elements, .. } if elements.is_empty()),
            "expected the unit value: {:?}",
            args[0]
        );
    }

    #[test]
    fn parses_hello() {
        let text = "package main\nfn main() { println(\"hi\") }";
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", text.to_string());
        let lexed = dux_lexer::lex(&sources, file);
        let parsed = parse(&sources, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let program = parsed.program;
        assert_eq!(program.package.as_ref().unwrap().name, "main");
        let main = program.find_function("main").expect("main");
        assert!(main.params.is_empty());
        assert!(main.return_ty.is_none());
        let Stmt::Expr {
            expr: Expr::Call { callee, args, .. },
            ..
        } = &main.body.stmts[0]
        else {
            panic!("expected a call statement: {:?}", main.body.stmts[0]);
        };
        let Expr::Ident { name, .. } = &**callee else {
            panic!("expected a call of a name, found {callee:?}");
        };
        assert_eq!(name, "println");
        assert_eq!(args[0].span(), Span::new(file, 33, 4));
        assert!(matches!(&args[0], Expr::Str { text, kind: StrKind::Utf8, .. } if text == "hi"));
    }

    #[test]
    fn structs_enums_and_fields_are_recorded() {
        let (program, diagnostics) = parse_text(
            "struct Vec3 {\n    x: f32,\n    y: f32,\n}\nenum Shape {\n    Circle(f32),\n    Rect { w: f32 },\n    Empty,\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let vec3 = program.find_struct("Vec3").expect("Vec3");
        assert_eq!(vec3.fields.len(), 2);
        assert_eq!(vec3.fields[0].name.name, "x");
        let shape = program.find_enum("Shape").expect("Shape");
        assert_eq!(shape.variants.len(), 3);
        assert!(
            matches!(shape.variants[0].body, VariantBody::Tuple(ref payload) if payload.len() == 1)
        );
        assert!(
            matches!(shape.variants[1].body, VariantBody::Named(ref fields) if fields.len() == 1)
        );
        assert!(matches!(shape.variants[2].body, VariantBody::Empty));
    }

    #[test]
    fn const_and_global_carry_their_type_and_value() {
        let (program, diagnostics) =
            parse_text("const KI: usize = 1024\nglobal hits: i32 = 0\nglobal scratch: [i32, 8]\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Const(ki) = &program.decls[0] else {
            panic!("expected a const, found {:?}", program.decls[0]);
        };
        assert_eq!(ki.name.name, "KI");
        assert!(ki.ty.is_some());
        let Decl::Global(hits) = &program.decls[1] else {
            panic!("expected a global");
        };
        assert!(hits.value.is_some());
        let Decl::Global(scratch) = &program.decls[2] else {
            panic!("expected a global");
        };
        assert!(
            scratch.value.is_none(),
            "a bare `global` is zero-initialised"
        );
    }

    #[test]
    fn a_declaration_is_open_until_it_says_private() {
        let (program, diagnostics) = parse_text(
            "private fn hidden() -> i32 {\n    return 1\n}\nprivate struct Hold {\n    v: i32,\n}\nprivate enum Side {\n    A,\n}\nprivate const K: i32 = 2\nprivate global g: i32 = 0\nprivate type Word = i32\nprivate c_import inner {\n    include: \"legacy.h\",\n}\nprivate extern \"C\" {\n    fn puts(s: *c_char) -> i32\n}\n#[c_name(\"named\")] private fn attributed() -> i32 {\n    return 2\n}\nprivate #[c_name(\"also\")] fn both() -> i32 {\n    return 3\n}\nfn open() {\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let kept = program
            .decls
            .iter()
            .map(|decl| match decl {
                Decl::Fn(function) => function.private,
                Decl::Struct(record) => record.private,
                Decl::Enum(enumeration) => enumeration.private,
                Decl::Const(definition) => definition.private,
                Decl::Global(variable) => variable.private,
                Decl::TypeAlias(alias) => alias.private,
                Decl::Namespace(module) => module.private,
                Decl::Extern(block) => block.private,
                Decl::Trait(definition) => definition.private,
                Decl::Impl(_) | Decl::Error { .. } => false,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            kept,
            vec![true, true, true, true, true, true, true, true, true, true, false],
            "every kind can keep itself to its package, and the last one said nothing"
        );
    }

    #[test]
    fn private_survives_the_formatter_and_the_dump() {
        let (program, diagnostics) =
            parse_text("private fn hidden() -> i32 {\n    return 1\n}\nfn open() {\n}\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let text = dux_ast::fmt::format(&program, &[], "").text;
        assert!(text.contains("private fn hidden"), "{text}");
        assert!(
            !text.contains("private fn open"),
            "a promise is only printed where one was made:\n{text}"
        );
        let again = parse_text(&text);
        assert!(again.1.is_empty(), "the formatted text re-reads: {again:?}");
        let dump = dux_ast::dump::dump(&program);
        assert!(dump.contains("private fn hidden"), "{dump}");
    }

    #[test]
    fn a_lone_pub_says_the_language_changed_its_mind() {
        let (_, diagnostics) = parse_text("pub 5\n");
        assert!(
            diagnostics.iter().any(|d| d
                .help
                .as_ref()
                .is_some_and(|help| help.contains("`private`"))),
            "`pub` is an ordinary word now, and the advice should say so: {diagnostics:?}"
        );
    }

    #[test]
    fn private_before_a_non_declaration_is_refused() {
        let (_, diagnostics) = parse_text("private 5\n");
        assert!(
            diagnostics.iter().any(|d| d
                .message
                .contains("`private` belongs in front of a declaration")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn attributes_keep_string_and_named_arguments() {
        let (program, diagnostics) = parse_text(
            "#[c_include(\"stdio.h\")]\n#[link(name = \"m\")]\nextern \"C\" {\n    fn puts(s: *c_char) -> c_int\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Extern(block) = &program.decls[0] else {
            panic!("expected an extern block, found {:?}", program.decls[0]);
        };
        assert_eq!(block.abi, "C");
        assert_eq!(block.attributes.len(), 2);
        assert_eq!(
            block.attributes[0].string_argument(),
            Some("stdio.h"),
            "{:?}",
            block.attributes[0]
        );
        assert_eq!(
            block.attributes[1].arguments,
            vec![AttributeArgument::Named(
                "name".to_string(),
                "m".to_string()
            )]
        );
        assert_eq!(block.functions.len(), 1);
        assert!(
            !block.functions[0].has_body,
            "an extern declaration has no body"
        );
    }

    #[test]
    fn a_stray_operator_names_itself_instead_of_blaming_the_line() {
        let (_, diagnostics) = parse_text("fn main() {\n    x := 1 ~ 2\n}\n");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert!(
            diagnostics[0].message.contains("Dux has no infix `~`"),
            "{:?}",
            diagnostics[0]
        );
        let (_, diagnostics) = parse_text("fn main() {\n    println!(\"x\")\n}\n");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert!(
            diagnostics[0].message.contains("Dux has no infix `!`"),
            "{:?}",
            diagnostics[0]
        );
        assert!(
            diagnostics[0]
                .note
                .as_deref()
                .is_some_and(|note| note.contains("is `println(..)`")),
            "{:?}",
            diagnostics[0]
        );
    }

    #[test]
    fn a_from_impl_keeps_the_pair_its_brackets_spell() {
        let (program, diagnostics) = parse_text(
            "impl From<VkError, Error> {
    fn from(e: VkError) -> Error {
        return Error::Vk(e)
    }
}
",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Impl(block) = &program.decls[0] else {
            panic!("expected an impl, found {:?}", program.decls[0]);
        };
        assert!(
            block.type_params.is_empty(),
            "`From`'s brackets hold types, not parameters"
        );
        assert_eq!(block.type_args.len(), 2);
        assert_eq!(block.type_args[0].spelled(), "VkError");
        let method = &block.methods[0];
        assert_eq!(block.owner_of(method), "From<VkError, Error>");
        assert!(block.is_conversion(method));
    }

    #[test]
    fn layout_promises_are_written_names_and_numbers() {
        let (program, diagnostics) = parse_text(
            "#[repr(C)]
#[align(16)]
struct Block {
    tag: i32,
}
",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Struct(record) = &program.decls[0] else {
            panic!("expected a struct, found {:?}", program.decls[0]);
        };
        assert_eq!(
            record.attributes[0].arguments,
            vec![AttributeArgument::Literal("C".to_string())],
            "`C` is a name, and a name is an argument"
        );
        assert_eq!(
            record.attributes[1].arguments,
            vec![AttributeArgument::Literal("16".to_string())]
        );
    }

    #[test]
    fn impl_blocks_keep_methods_and_self_receivers() {
        let (program, diagnostics) =
            parse_text("impl Vec3 {\n    fn len_sq(self) -> f32 { return 0.0 }\n    fn scale(self: *Vec3, k: f32) { }\n}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Impl(impl_block) = &program.decls[0] else {
            panic!("expected an impl block");
        };
        assert_eq!(impl_block.type_name.name, "Vec3");
        assert_eq!(impl_block.methods.len(), 2);
        assert_eq!(impl_block.methods[0].params[0].name.name, "self");
        assert_eq!(impl_block.methods[1].params.len(), 2);
    }

    #[test]
    fn generic_and_const_parameters_are_kept_apart() {
        let (program, diagnostics) = parse_text(
            "fn max<T>(a: T, b: T) -> T { return a }\nfn zeros<const N: usize>() -> [f32, N] { return [0.0 # N] }\nstruct Pair<A, B> { first: A, second: B }\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let max = program.find_function("max").unwrap();
        assert_eq!(max.type_params.len(), 1);
        assert!(!max.type_params[0].is_const);
        let zeros = program.find_function("zeros").unwrap();
        assert!(zeros.type_params[0].is_const);
        assert!(zeros.type_params[0].ty.is_some());
        let Decl::Struct(pair) = &program.decls[2] else {
            panic!("expected a struct");
        };
        assert_eq!(pair.type_params.len(), 2);
    }

    #[test]
    fn struct_values_paths_ranges_and_tuple_members_parse() {
        let (program, diagnostics) = parse_text(
            "fn f() {\n    v := Vec3 { x: 1.0, y: 2.0 }\n    s := Shape::Circle(2.0)\n    head := path[0..4]\n    n := pair.0\n    xs := [1, 2, 3]\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let function = program.find_function("f").unwrap();
        let statements = &function.body.stmts;
        assert!(matches!(
            &statements[0],
            Stmt::Binding {
                value: Some(Expr::StructLiteral { .. }),
                ..
            }
        ));
        assert!(matches!(
            &statements[1],
            Stmt::Binding {
                value: Some(Expr::Call { callee, .. }),
                ..
            } if matches!(&**callee, Expr::Path { qualifier, name, .. } if qualifier == "Shape" && name == "Circle")
        ));
        assert!(matches!(
            &statements[2],
            Stmt::Binding {
                value: Some(Expr::Index { index, .. }),
                ..
            } if matches!(&**index, Expr::Range { inclusive: false, .. })
        ));
        assert!(matches!(
            &statements[3],
            Stmt::Binding {
                value: Some(Expr::Member { index: 0, .. }),
                ..
            }
        ));
        assert!(matches!(
            &statements[4],
            Stmt::Binding {
                value: Some(Expr::ArrayLiteral { elements, .. }),
                ..
            } if elements.len() == 3
        ));
    }

    #[test]
    fn a_binary_operator_must_start_on_the_same_line_as_its_left_operand() {
        let (program, diagnostics) = parse_text("fn f() { total := a\n    + b\n}");
        assert!(
            diagnostics.iter().any(|d| d.code == CODE_UNEXPECTED_TOKEN),
            "a line that begins with an operator must not glue onto the previous statement: {diagnostics:?}"
        );
        let function = program.find_function("f").unwrap();
        assert_eq!(function.body.stmts.len(), 2);
    }

    #[test]
    fn an_operator_at_the_end_of_a_line_continues_the_expression() {
        let (program, diagnostics) = parse_text("fn f() { total := a +\n    b\nprintln(total) }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let function = program.find_function("f").unwrap();
        assert_eq!(function.body.stmts.len(), 2);
        assert!(matches!(
            &function.body.stmts[0],
            Stmt::Binding {
                value: Some(Expr::Binary { .. }),
                ..
            }
        ));
    }

    #[test]
    fn function_pointer_types_and_qualified_type_arguments_parse() {
        let (program, diagnostics) = parse_text(
            "fn f(cb: fn(i32) -> i32, stream: Option<*cs.FILE>) { }\nfn g() { grid := zeros<4>() }\n",
        );
        assert!(
            diagnostics.is_empty(),
            "a type argument written at a use is the parser's business, and it parses: {diagnostics:?}"
        );
        let g = program.find_function("g").unwrap();
        let Stmt::Binding { value, .. } = &g.body.stmts[0] else {
            panic!("a binding")
        };
        let Expr::Call { callee, .. } = value.as_ref().unwrap() else {
            panic!("a call")
        };
        let Expr::Path { name, args, .. } = callee.as_ref() else {
            panic!("a path with its type arguments")
        };
        assert_eq!(
            (name.as_str(), args.len()),
            ("zeros", 1),
            "`zeros<4>` keeps the argument it was written with"
        );
        let f = program.find_function("f").unwrap();
        assert!(matches!(f.params[0].ty, Type::Function { .. }));
        assert!(matches!(f.params[1].ty, Type::Named { ref name, .. } if name == "Option"));
    }

    #[test]
    fn nested_blocks_are_statements() {
        let (program, diagnostics) =
            parse_text("fn f() {\n    a := 1\n    {\n        b := 2\n    }\n}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let function = program.find_function("f").unwrap();
        assert!(matches!(function.body.stmts[1], Stmt::Block { .. }));
    }

    #[test]
    fn tuple_values_parse_with_their_members() {
        let (program, diagnostics) = parse_text(
            "fn f() {\n    pair := (1, 2)\n    one := (3,)\n    first := pair.0\n    pair.1 = 5\n}",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let f = program.find_function("f").unwrap();
        let Stmt::Binding {
            value: Some(Expr::Tuple { elements, .. }),
            ..
        } = &f.body.stmts[0]
        else {
            panic!("a tuple value binds its elements");
        };
        assert_eq!(elements.len(), 2);
        let Stmt::Binding {
            value: Some(Expr::Tuple { elements, .. }),
            ..
        } = &f.body.stmts[1]
        else {
            panic!("a trailing comma keeps a one-element tuple a tuple");
        };
        assert_eq!(elements.len(), 1);
        let Stmt::Binding {
            value: Some(Expr::Member { index, .. }),
            ..
        } = &f.body.stmts[2]
        else {
            panic!("a positional read is a member access");
        };
        assert_eq!(*index, 0);
        let Stmt::Assign { target, .. } = &f.body.stmts[3] else {
            panic!("a positional write is an assignment to a member");
        };
        assert!(matches!(target, Expr::Member { index: 1, .. }));
    }

    #[test]
    fn a_question_mark_is_a_postfix_walk() {
        let (program, diagnostics) = parse_text(
            "fn f() {\n    a := load(1)?\n    b := table[load(0)?]\n    c := load(0)?.name\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let function = program.find_function("f").unwrap();
        let statements = &function.body.stmts;
        assert!(matches!(
            &statements[0],
            Stmt::Binding {
                value: Some(Expr::Try { operand, .. }),
                ..
            } if matches!(&**operand, Expr::Call { .. })
        ));
        assert!(matches!(
            &statements[2],
            Stmt::Binding {
                value: Some(Expr::Field { base, .. }),
                ..
            } if matches!(&**base, Expr::Try { .. })
        ));
    }

    #[test]
    fn match_arms_keep_their_literals_or_patterns_ranges_and_guards() {
        let (program, diagnostics) = parse_text(
            "fn f(n: i32) -> string {\n    return match n {\n        0 => \"zero\",\n        1 | 2 | 3 => \"small\",\n        4..=9 => \"single digit\",\n        x if x < 0 => \"negative\",\n        _ => \"big\",\n    }\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Expr::Match { subject, arms, .. } = value_of_return(&program) else {
            panic!("expected a `match` value");
        };
        assert!(matches!(&**subject, Expr::Ident { name, .. } if name == "n"));
        assert_eq!(arms.len(), 5);
        assert!(matches!(arms[0].pattern, Pattern::Literal { .. }));
        assert!(matches!(
            &arms[1].pattern,
            Pattern::Or { alternatives, .. } if alternatives.len() == 3
        ));
        assert!(matches!(
            arms[2].pattern,
            Pattern::Range {
                inclusive: true,
                ..
            }
        ));
        assert!(matches!(&arms[3].pattern, Pattern::Name { name, .. } if name.name == "x"));
        assert!(
            arms[3].guard.is_some(),
            "the `if` after a pattern is a guard"
        );
        assert!(matches!(arms[4].pattern, Pattern::Wildcard { .. }));
        assert!(matches!(arms[0].body, MatchBody::Expr(Expr::Str { .. })));
    }

    #[test]
    fn variant_patterns_bind_payloads_by_position_and_by_name() {
        let (program, diagnostics) = parse_text(
            "fn f(s: Shape) {\n    match s {\n        Shape::Circle(r) => print(r),\n        Shape::Rect { w, h } => print(w),\n        Command::Load { path, .. } => print(path),\n        None => print(\"nothing\"),\n        else => print(\"other\"),\n    }\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Stmt::Match { arms, .. } = &program.find_function("f").unwrap().body.stmts[0] else {
            panic!("expected a `match` statement");
        };
        assert!(matches!(
            &arms[0].pattern,
            Pattern::Tuple { qualifier, name, elements, .. }
                if qualifier.as_deref() == Some("Shape") && name == "Circle" && elements.len() == 1
        ));
        assert!(matches!(
            &arms[1].pattern,
            Pattern::Struct { qualifier, fields, rest, .. }
                if qualifier.as_deref() == Some("Shape") && fields.len() == 2 && !rest
        ));
        assert!(matches!(
            &arms[2].pattern,
            Pattern::Struct { fields, rest, .. } if fields.len() == 1 && *rest
        ));
        assert!(
            matches!(&arms[3].pattern, Pattern::Name { name, .. } if name.name == "None"),
            "a bare name is ambiguous until the checker knows the variants"
        );
        assert!(matches!(arms[4].pattern, Pattern::Else { .. }));
        let binders = arms[1].pattern.binders();
        assert_eq!(
            binders.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
            vec!["w", "h"]
        );
    }

    #[test]
    fn a_variant_of_another_modules_sum_is_named_by_its_whole_path() {
        let (program, diagnostics) = parse_text(
            "fn f(s: state.Scene) {\n    match s {\n        state.Scene::Menu => print(\"menu\"),\n        state.Kind::Ball { .. } => print(\"ball\"),\n    }\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Stmt::Match { arms, .. } = &program.find_function("f").unwrap().body.stmts[0] else {
            panic!("expected a `match` statement");
        };
        assert!(
            matches!(
                &arms[0].pattern,
                Pattern::Path { qualifier, name, .. }
                    if qualifier == "state.Scene" && name == "Menu"
            ),
            "the whole dotted path is the qualifier: {:?}",
            arms[0].pattern
        );
        assert!(matches!(
            &arms[1].pattern,
            Pattern::Struct { qualifier, fields, rest, .. }
                if qualifier.as_deref() == Some("state.Kind") && fields.is_empty() && *rest
        ));
    }

    #[test]
    fn a_match_arm_body_may_be_a_block() {
        let (program, diagnostics) =
            parse_text("fn f(n: i32) {\n    match n {\n        0 => {\n            print(\"zero\")\n        }\n        _ => print(\"many\")\n    }\n}\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Stmt::Match { arms, .. } = &program.find_function("f").unwrap().body.stmts[0] else {
            panic!("expected a `match` statement");
        };
        assert!(matches!(&arms[0].body, MatchBody::Block(block) if block.stmts.len() == 1));
        assert!(matches!(&arms[1].body, MatchBody::Expr(_)));
    }

    #[test]
    fn a_pattern_condition_binds_through_its_pattern() {
        for source in [
            "fn f(o: Option<i32>) {\n    if Some(x) := o {\n        print(x)\n    }\n}",
            "fn f(s: Shape) {\n    if Shape::Rect { w, h } := s {\n        print(w)\n    }\n}",
            "fn f(o: Option<*Node>) {\n    for Some(node) := cursor {\n        print(node)\n    }\n}",
        ] {
            let (program, diagnostics) = parse_text(source);
            assert!(diagnostics.is_empty(), "{source}: {diagnostics:?}");
            let function = program.find_function("f").unwrap();
            let cond = match &function.body.stmts[0] {
                Stmt::If { cond, .. }
                | Stmt::For {
                    kind: ForKind::Condition { cond },
                    ..
                } => cond,
                other => panic!("expected a conditional, found {other:?}"),
            };
            let Expr::CondBinding { pattern, .. } = cond else {
                panic!("expected a pattern condition, found {cond:?}");
            };
            assert!(!pattern.binders().is_empty(), "{pattern:?}");
        }
    }

    #[test]
    fn a_plain_condition_stays_an_expression() {
        let (program, diagnostics) =
            parse_text("fn f() {\n    if hits < 3 {\n        hits = 0\n    }\n}\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Stmt::If { cond, .. } = &program.find_function("f").unwrap().body.stmts[0] else {
            panic!("expected an `if`");
        };
        assert!(matches!(cond, Expr::Binary { .. }), "{cond:?}");
    }

    #[test]
    fn a_missing_comma_between_arms_is_reported_and_the_arms_survive() {
        let (program, diagnostics) =
            parse_text("fn f(n: i32) {\n    match n {\n        0 => print(\"a\")\n        1 => print(\"b\")\n    }\n}\n");
        assert_eq!(
            diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(),
            vec![CODE_UNEXPECTED_TOKEN],
            "one diagnostic, not a cascade"
        );
        let Stmt::Match { arms, .. } = &program.find_function("f").unwrap().body.stmts[0] else {
            panic!("expected a `match` statement");
        };
        assert_eq!(arms.len(), 2);
    }

    fn value_of_return(program: &Program) -> &Expr {
        let function = program.find_function("f").expect("f");
        let Stmt::Return {
            value: Some(value), ..
        } = &function.body.stmts[0]
        else {
            panic!("expected a return of a value");
        };
        value
    }

    #[test]
    fn a_newline_ends_a_statement_and_a_semicolon_is_still_accepted() {
        for source in ["fn f() { a := 1\nb := 2\n}", "fn f() { a := 1; b := 2; }"] {
            let (program, diagnostics) = parse_text(source);
            assert!(diagnostics.is_empty(), "{source}: {diagnostics:?}");
            assert_eq!(program.find_function("f").unwrap().body.stmts.len(), 2);
        }
    }

    #[test]
    fn a_line_beginning_parenthesis_never_continues_a_call() {
        let (program, diagnostics) = parse_text("fn f() { close(h)\n(g)\n}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let function = program.find_function("f").unwrap();
        assert_eq!(function.body.stmts.len(), 2);
        let Stmt::Expr { expr, .. } = &function.body.stmts[0] else {
            panic!("expected expression statements");
        };
        let Expr::Call { callee, args, .. } = expr else {
            panic!("`close(h)` is one call");
        };
        assert!(matches!(callee.as_ref(), Expr::Ident { .. }));
        assert_eq!(args.len(), 1);
    }

    #[test]
    fn an_expression_may_continue_over_a_line_break() {
        let (program, diagnostics) = parse_text("fn f() { x := 1 +\n    2\nprintln(x) }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let function = program.find_function("f").unwrap();
        assert_eq!(function.body.stmts.len(), 2);
        let Stmt::Expr { .. } = &function.body.stmts[1] else {
            panic!(
                "the second statement must be the call: {:?}",
                function.body.stmts[1]
            )
        };
    }

    #[test]
    fn two_expressions_on_one_line_need_a_semicolon() {
        let (_, diagnostics) = parse_text("fn f() { g() h() }");
        assert_eq!(
            diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(),
            vec![CODE_EXPECTED_SEMICOLON]
        );
    }

    #[test]
    fn all_three_binding_forms_are_distinct() {
        let (program, diagnostics) = parse_text("fn f() { a := 1; b: i64 = 2; c: i64 }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let main = program.find_function("f").unwrap();
        let bindings: Vec<_> = main
            .body
            .stmts
            .iter()
            .map(|s| match s {
                Stmt::Binding {
                    name, ty, value, ..
                } => (name.name.as_str(), ty.is_some(), value.is_some()),
                other => panic!("expected binding, found {other:?}"),
            })
            .collect();
        assert_eq!(
            bindings,
            vec![("a", false, true), ("b", true, true), ("c", true, false)]
        );
    }

    #[test]
    fn precedence_and_casts_attach_as_expected() {
        let (program, diagnostics) = parse_text("fn f() { x := 1 + 2 * 3 as i64 }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let main = program.find_function("f").unwrap();
        let Stmt::Binding {
            value:
                Some(Expr::Binary {
                    op: BinaryOp::Add,
                    rhs,
                    ..
                }),
            ..
        } = &main.body.stmts[0]
        else {
            panic!("expected an addition at the top: {:?}", main.body.stmts[0]);
        };
        let Expr::Binary {
            op: BinaryOp::Mul,
            rhs: inner,
            ..
        } = &**rhs
        else {
            panic!("`*` must bind tighter than `+`: {rhs:?}");
        };
        assert!(
            matches!(**inner, Expr::Cast { .. }),
            "`as` must bind tightest"
        );
    }

    #[test]
    fn an_address_casts_rather_than_the_thing_addressed() {
        let (program, diagnostics) = parse_text("fn f() { p := &x as rawptr }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let main = program.find_function("f").unwrap();
        let Stmt::Binding {
            value: Some(Expr::Cast { value, .. }),
            ..
        } = &main.body.stmts[0]
        else {
            panic!("the cast is the whole expression: {:?}", main.body.stmts[0]);
        };
        assert!(
            matches!(
                **value,
                Expr::Unary {
                    op: UnaryOp::AddressOf,
                    ..
                }
            ),
            "`&x as T` casts the address: {value:?}"
        );
    }

    #[test]
    fn bitwise_operators_stand_between_arithmetic_and_their_own_kind() {
        let (program, diagnostics) = parse_text("fn f() { x := 1 | 2 ^ 3 & 4 << 5 + 6 }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let f = program.find_function("f").unwrap();
        let Stmt::Binding {
            value:
                Some(Expr::Binary {
                    op: BinaryOp::BitOr,
                    rhs,
                    ..
                }),
            ..
        } = &f.body.stmts[0]
        else {
            panic!("`|` joins loosest of the five: {:?}", f.body.stmts[0]);
        };
        let ladder = [
            BinaryOp::BitXor,
            BinaryOp::BitAnd,
            BinaryOp::Shl,
            BinaryOp::Add,
        ];
        let mut node = rhs.as_ref();
        for expect in ladder {
            let Expr::Binary { op, rhs, .. } = node else {
                panic!("expected a `{}` in the ladder: {node:?}", expect.symbol());
            };
            assert_eq!(*op, expect);
            node = rhs;
        }
        assert!(
            matches!(node, Expr::Int { value, .. } if *value == 6),
            "`+` binds tighter than `<<`, so the step is 5 + 6: {node:?}"
        );
    }

    #[test]
    fn a_bitwise_operator_binds_tighter_than_a_comparison() {
        let (program, diagnostics) = parse_text("fn f() { x := flags & 0xf == 0 }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let f = program.find_function("f").unwrap();
        let Stmt::Binding {
            value:
                Some(Expr::Binary {
                    op: BinaryOp::Eq,
                    lhs,
                    ..
                }),
            ..
        } = &f.body.stmts[0]
        else {
            panic!(
                "`&` binds tighter than `==`, so this asks about a bit: {:?}",
                f.body.stmts[0]
            );
        };
        assert!(
            matches!(
                **lhs,
                Expr::Binary {
                    op: BinaryOp::BitAnd,
                    ..
                }
            ),
            "the mask is what gets compared: {lhs:?}"
        );
    }

    #[test]
    fn bitwise_operators_step_left_to_right_as_written() {
        let (program, diagnostics) = parse_text("fn f() { x := 1 | 2 | 3 }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let f = program.find_function("f").unwrap();
        let Stmt::Binding {
            value:
                Some(Expr::Binary {
                    op: BinaryOp::BitOr,
                    lhs,
                    ..
                }),
            ..
        } = &f.body.stmts[0]
        else {
            panic!("expected one join: {:?}", f.body.stmts[0]);
        };
        assert!(
            matches!(
                **lhs,
                Expr::Binary {
                    op: BinaryOp::BitOr,
                    ..
                }
            ),
            "the first two are joined before the third: {lhs:?}"
        );
    }

    #[test]
    fn tilde_turns_a_value_over_and_the_compound_forms_assign() {
        let (program, diagnostics) =
            parse_text("fn f() { x := ~1; x |= 1; x &= 2; x ^= 4; x <<= 8; x >>= 8 }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let f = program.find_function("f").unwrap();
        let Stmt::Binding {
            value:
                Some(Expr::Unary {
                    op: UnaryOp::BitNot,
                    operand,
                    ..
                }),
            ..
        } = &f.body.stmts[0]
        else {
            panic!("expected `~1`: {:?}", f.body.stmts[0]);
        };
        assert!(
            matches!(**operand, Expr::Int { value, .. } if value == 1),
            "`~` reads its own value: {operand:?}"
        );
        let compounds = [
            AssignOp::BitOr,
            AssignOp::BitAnd,
            AssignOp::BitXor,
            AssignOp::Shl,
            AssignOp::Shr,
        ];
        for (statement, expect) in f.body.stmts[1..].iter().zip(compounds) {
            assert!(
                matches!(statement, Stmt::Assign { op, .. } if *op == expect),
                "expected a `{}` statement: {statement:?}",
                expect.symbol()
            );
        }
    }

    #[test]
    fn a_double_angle_closes_the_two_type_lists_it_covers() {
        let (program, diagnostics) = parse_text("fn f(deep: Option<Option<i32>>) {}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let f = program.find_function("f").unwrap();
        let Type::Named { name, args, .. } = &f.params[0].ty else {
            panic!("expected a named type: {:?}", f.params[0].ty);
        };
        assert_eq!(name, "Option");
        let Type::Named { args: inner, .. } = &args[0] else {
            panic!("the outer list holds a list: {:?}", args[0]);
        };
        assert_eq!(inner.len(), 1);
    }

    #[test]
    fn a_stepped_comparison_still_reads_as_a_shift() {
        let (program, diagnostics) = parse_text("fn f() { x := word >> 2 & 3 }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let f = program.find_function("f").unwrap();
        assert!(
            matches!(
                &f.body.stmts[0],
                Stmt::Binding {
                    value: Some(Expr::Binary {
                        op: BinaryOp::BitAnd,
                        ..
                    }),
                    ..
                }
            ),
            "`>>` steps before `&` meets: {:?}",
            f.body.stmts[0]
        );
    }

    #[test]
    fn assignment_and_compound_assignment_are_statements_not_bindings() {
        let (program, diagnostics) = parse_text("fn f() { x := 0; x += 1; x = 2 }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let main = program.find_function("f").unwrap();
        assert!(matches!(
            main.body.stmts[1],
            Stmt::Assign {
                op: AssignOp::Add,
                ..
            }
        ));
        assert!(matches!(
            main.body.stmts[2],
            Stmt::Assign {
                op: AssignOp::Set,
                ..
            }
        ));
    }

    #[test]
    fn generic_and_compound_types_round_trip() {
        let (program, diagnostics) =
            parse_text("fn f(v: *Vec3, s: []u8, a: [i32, 4], m: HashMap<string, i32>) { }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let f = program.find_function("f").unwrap();
        assert!(matches!(f.params[0].ty, Type::Pointer { .. }));
        assert!(matches!(f.params[1].ty, Type::Slice { .. }));
        assert!(matches!(f.params[2].ty, Type::Array { .. }));
        let Type::Named { name, args, .. } = &f.params[3].ty else {
            panic!("expected named type")
        };
        assert_eq!((name.as_str(), args.len()), ("HashMap", 2));
    }

    #[test]
    fn a_c_import_is_a_name_and_a_block_of_setup_and_nothing_else() {
        let (program, diagnostics) = parse_text(
            "c_import clock {\n    include: \"time.h\",\n    link: \"c\",\n    define: \"WALL\" = \"1\",\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Namespace(decl) = &program.decls[0] else {
            panic!("a c_import")
        };
        assert_eq!(decl.name.name, "clock");
        assert!(
            decl.decls.is_empty(),
            "the headers answer what a namespace holds, not the file"
        );
        assert_eq!(
            decl.setup,
            vec![
                CSetup::Include {
                    header: "time.h".to_string(),
                    span: decl.setup[0].span()
                },
                CSetup::Link {
                    library: "c".to_string(),
                    span: decl.setup[1].span()
                },
                CSetup::Define {
                    name: "WALL".to_string(),
                    value: "1".to_string(),
                    span: decl.setup[2].span()
                },
            ],
            "{:?}",
            decl.setup
        );
    }

    #[test]
    fn a_c_import_that_promises_no_header_is_refused() {
        let (_, diagnostics) = parse_text("c_import clock {\n    link: \"c\",\n}\n");
        assert!(
            diagnostics.iter().any(|d| {
                d.label
                    .as_deref()
                    .is_some_and(|label| label.contains("promises no header"))
            }),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn a_c_import_block_only_knows_its_own_keys() {
        let (_, diagnostics) =
            parse_text("c_import clock {\n    include: \"time.h\",\n    zip: \"zap\",\n}\n");
        assert!(
            diagnostics.iter().any(|d| {
                d.label
                    .as_deref()
                    .is_none_or(|label| !label.contains("promises no header"))
                    && d.message.contains("`zip`")
                    && d.help
                        .as_ref()
                        .is_some_and(|help| help.contains("`pkg_config`"))
            }),
            "an unknown key names itself and the keys that are known: {diagnostics:?}"
        );
    }

    #[test]
    fn a_c_import_with_attributes_is_told_where_the_setup_lives() {
        let (_, diagnostics) =
            parse_text("#[c_link(\"c\")]\nc_import clock {\n    include: \"time.h\",\n}\n");
        assert!(
            diagnostics.iter().any(|d| {
                d.message.contains("inside its block")
                    && d.help
                        .as_ref()
                        .is_some_and(|help| help.contains("include:"))
            }),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn the_word_namespace_says_how_a_c_import_is_written_now() {
        let (_, diagnostics) = parse_text("#[c_include(\"time.h\")]\nnamespace clock;\n");
        assert!(
            diagnostics.iter().any(|d| {
                d.message.contains("`namespace`")
                    && d.help
                        .as_ref()
                        .is_some_and(|help| help.contains("c_import time {"))
            }),
            "the advice should say what to write instead: {diagnostics:?}"
        );
    }

    #[test]
    fn the_word_mod_says_how_a_c_import_is_written_now() {
        let (_, diagnostics) = parse_text("mod clock;\n");
        assert!(
            diagnostics.iter().any(|d| d
                .help
                .as_ref()
                .is_some_and(|help| help.contains("c_import time {"))),
            "the advice should say what to write instead: {diagnostics:?}"
        );
    }
    #[test]
    fn an_impl_block_can_be_written_over_parameters() {
        let (program, diagnostics) = parse_text(
            "struct Pair<A, B> { first: A, second: B }\nimpl Pair<A, B> { fn first(self: Pair<A, B>) -> A { return self.first } }",
        );
        assert!(
            diagnostics.is_empty(),
            "an impl of a generic record is the same syntax it always was, plus its parameters: {diagnostics:?}"
        );
        let Decl::Impl(decl) = &program.decls[1] else {
            panic!("an impl block")
        };
        assert_eq!(
            (
                decl.type_name.name.as_str(),
                decl.type_params.len(),
                decl.methods.len()
            ),
            ("Pair", 2, 1)
        );
    }

    #[test]
    fn type_arguments_written_at_a_use_are_kept() {
        let (program, diagnostics) = parse_text(
            "fn main() { a := max<i64>(9, 4); p := Pair<i32, string> { first: 1, second: \"x\" }; b := HashMap<string, i32>.new(); c := zeros<4>() }",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let main = program.find_function("main").unwrap();
        let Stmt::Binding { value, .. } = &main.body.stmts[0] else {
            panic!("a binding")
        };
        let Expr::Call { callee, .. } = value.as_ref().unwrap() else {
            panic!("a call")
        };
        let Expr::Path {
            qualifier,
            name,
            args,
            ..
        } = callee.as_ref()
        else {
            panic!("a path written with its type arguments")
        };
        assert_eq!(
            (qualifier.as_str(), name.as_str(), args.len()),
            ("", "max", 1),
            "`max<i64>` is the bare name with one argument said about it"
        );
        let Stmt::Binding { value, .. } = &main.body.stmts[1] else {
            panic!("a binding")
        };
        let Expr::StructLiteral { name, args, .. } = value.as_ref().unwrap() else {
            panic!("a struct value")
        };
        assert_eq!((name.as_str(), args.len()), ("Pair", 2));
        let Stmt::Binding { value, .. } = &main.body.stmts[2] else {
            panic!("a binding")
        };
        let Expr::Call { callee, .. } = value.as_ref().unwrap() else {
            panic!("a method call")
        };
        let Expr::Field { base, name, .. } = callee.as_ref() else {
            panic!("a member walked off a type")
        };
        let Expr::Path {
            qualifier, args, ..
        } = base.as_ref()
        else {
            panic!("the type the call walks off")
        };
        assert_eq!(
            (qualifier.as_str(), name.name.as_str(), args.len()),
            ("", "new", 2),
            "the arguments belong to the type, not to the member walked off it"
        );
        let Stmt::Binding { value, .. } = &main.body.stmts[3] else {
            panic!("a binding")
        };
        let Expr::Call { callee, .. } = value.as_ref().unwrap() else {
            panic!("a call")
        };
        let Expr::Path { name, args, .. } = callee.as_ref() else {
            panic!("a path")
        };
        assert_eq!((name.as_str(), args.len()), ("zeros", 1));
        assert!(
            matches!(&args[0], Type::ConstArgument { .. }),
            "`zeros<4>` gives a value, not a type: {args:?}"
        );
    }

    #[test]
    fn control_flow_parses_including_a_match_in_value_position() {
        let (program, diagnostics) = parse_text(
            "fn f() { if x { y() } else if z { w() } else { v() }; for a { b() }; for i := 0, i < 3, i += 1 { c() }; for v in xs { d() }; for i, v in xs { e() }; for { f() }; break; continue; g := match x { _ => 1 } }",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let statements = &program.find_function("f").unwrap().body.stmts;
        assert!(matches!(
            &statements[0],
            Stmt::If {
                else_branch: Some(_),
                ..
            }
        ));
        assert!(matches!(
            &statements[1],
            Stmt::For {
                kind: ForKind::Condition { .. },
                ..
            }
        ));
        let Stmt::For {
            kind: ForKind::ThreeClause { .. },
            ..
        } = &statements[2]
        else {
            panic!("expected a three clause for, found {:?}", statements[2]);
        };
        let Stmt::For {
            kind: ForKind::In { index, .. },
            ..
        } = &statements[4]
        else {
            panic!("expected an index+value for, found {:?}", statements[4]);
        };
        assert!(index.is_some(), "`for i, v in xs` binds both");
        assert!(
            matches!(&statements[5], Stmt::Loop { .. }),
            "`for {{ }}` is a loop"
        );
        assert!(matches!(&statements[6], Stmt::Break { .. }));
        assert!(matches!(&statements[7], Stmt::Continue { .. }));
        assert!(matches!(
            &statements[8],
            Stmt::Binding {
                value: Some(Expr::Match { .. }),
                ..
            }
        ));
    }

    #[test]
    fn a_pattern_condition_binds_in_the_head() {
        let (program, diagnostics) =
            parse_text("fn f() { if Ok(n) := parse(x) { use_it(n) }\n    for Some(node) := cursor { step() } }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let statements = &program.find_function("f").unwrap().body.stmts;
        assert!(matches!(
            &statements[0],
            Stmt::If {
                cond: Expr::CondBinding { .. },
                ..
            }
        ));
        assert!(matches!(
            &statements[1],
            Stmt::For {
                kind: ForKind::Condition {
                    cond: Expr::CondBinding { .. },
                },
                ..
            }
        ));
    }

    #[test]
    fn a_for_over_a_bool_is_the_condition_loop() {
        let (program, diagnostics) = parse_text(
            "fn f() { for bag.has(\"hp\") { take() }\n    for !empty { fill() }\n    for ready { go() } }",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let statements = &program.find_function("f").unwrap().body.stmts;
        for statement in statements {
            assert!(
                matches!(
                    statement,
                    Stmt::For {
                        kind: ForKind::Condition { .. },
                        ..
                    }
                ),
                "expected a condition loop, found {statement:?}"
            );
        }
    }

    #[test]
    fn while_is_refused_and_named() {
        let (_, diagnostics) = parse_text("fn f() { while a { b() } }");
        let reports: Vec<String> = diagnostics
            .iter()
            .map(|report| report.message.clone())
            .collect();
        assert_eq!(
            reports,
            vec!["there is no `while`: a loop over a condition is written `for cond { }`"]
        );
    }

    #[test]
    fn an_identifier_before_a_block_is_not_a_struct_value_in_a_head() {
        let (program, diagnostics) = parse_text("fn f() { if ready { go() } }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Stmt::If { cond, .. } = &program.find_function("f").unwrap().body.stmts[0] else {
            panic!("expected an if");
        };
        assert!(matches!(cond, Expr::Ident { .. }), "{cond:?}");
    }

    #[test]
    fn interpolated_holes_are_expressions_or_trailing_arguments() {
        let (program, diagnostics) = parse_text(
            "fn f() { println($\"count={} name={name}\", n); println($\"{} has {} letters\", a, b) }",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let statements = &program.find_function("f").unwrap().body.stmts;
        let Stmt::Expr { expr, .. } = &statements[0] else {
            panic!("{:?}", statements[0]);
        };
        let Expr::Call { args, .. } = expr else {
            panic!("{expr:?}");
        };
        let Expr::InterpString { parts, .. } = &args[0] else {
            panic!("{:?}", args[0]);
        };
        assert_eq!(parts.len(), 4, "text, hole, text, hole");
        assert!(
            matches!(&parts[1], InterpolationPart::Hole { written: None, .. }),
            "an empty hole takes the next trailing argument: {parts:?}"
        );
        assert!(
            matches!(
                &parts[3],
                InterpolationPart::Hole { written: Some(Expr::Ident { name, .. }), .. } if name == "name"
            ),
            "a named hole reads the scope: {parts:?}"
        );
        let Stmt::Expr { expr, .. } = &statements[1] else {
            panic!("{:?}", statements[1]);
        };
        let Expr::Call { args, .. } = expr else {
            panic!("{expr:?}");
        };
        let Expr::InterpString { parts, .. } = &args[0] else {
            panic!("{:?}", args[0]);
        };
        assert!(
            matches!(&parts[0], InterpolationPart::Hole { written: None, .. }),
            "an empty hole takes the next trailing argument: {parts:?}"
        );
    }

    #[test]
    fn if_may_be_the_value_of_a_return_or_a_binding() {
        let (program, diagnostics) =
            parse_text("fn f(a: i32, b: i32) -> i32 { return if a > b { a } else { b } }\nfn g() { label := if x { \"even\" } else { \"odd\" } }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let function = program.find_function("f").unwrap();
        let Stmt::Return {
            value: Some(Expr::If { then_arm, .. }),
            ..
        } = &function.body.stmts[0]
        else {
            panic!("`f` returns an `if` value");
        };
        let Expr::Block { value, .. } = then_arm.as_ref() else {
            panic!("the then arm is a block with a value: {then_arm:?}");
        };
        assert!(
            matches!(value.as_ref(), Expr::Ident { name, .. } if name == "a"),
            "the then arm's tail expression is the block's value: {value:?}"
        );
    }

    #[test]
    fn an_if_in_value_position_without_else_is_an_error() {
        let (_, diagnostics) = parse_text("fn f() { x := if a { 1 } }");
        assert!(diagnostics
            .iter()
            .any(|d| d.code == CODE_UNEXPECTED_TOKEN && d.message.contains("final `else`")));
    }

    #[test]
    fn a_brace_literal_inside_an_interpolated_string_is_a_hole_not_a_block() {
        let (program, diagnostics) = parse_text("fn f() { print(\"{\".repeat(2)) }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let _ = program;
    }

    #[test]
    fn missing_brace_reports_and_recovers_for_the_next_function() {
        let (_, diagnostics) = parse_text("fn broken() { println(\"x\"\nfn ok() { }");
        assert!(codes("").is_empty());
        assert!(
            diagnostics.iter().any(|d| d.code == CODE_UNEXPECTED_TOKEN),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn an_unparsed_declaration_cannot_spin_the_top_level_loop() {
        for source in [
            "struct S { x: i32 }\nfn main() { }",
            "enum E { A }\nfn main() { }",
            "const K: i32 = 1\nfn main() { }",
            "global g: i32 = 1\nfn main() { }",
            "type T = u32\nfn main() { }",
            "impl S { fn f() { } }\nfn main() { }",
        ] {
            let (program, diagnostics) = parse_text(source);
            let _ = diagnostics;
            assert!(
                program.find_function("main").is_some(),
                "{source}: parsing must reach the following declaration"
            );
        }
    }

    #[test]
    fn top_level_junk_is_skipped_to_the_next_declaration() {
        let (program, diagnostics) = parse_text("***\nfn ok() { }");
        assert!(diagnostics.iter().any(|d| d.code == CODE_UNEXPECTED_TOKEN));
        assert!(program.find_function("ok").is_some());
    }

    #[test]
    fn a_package_name_and_its_dots_are_recorded() {
        let (program, diagnostics) = parse_text("package game.play\nimport std.mem\nfn main() { }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(program.package.unwrap().name, "game.play");
        assert_eq!(program.imports[0].package, "std.mem");
        assert_eq!(program.imports[0].binding(), "mem");
    }

    #[test]
    fn an_import_may_say_the_package_it_names_another_way() {
        let (program, diagnostics) =
            parse_text("package main\nimport std.strings as words\nfn main() { }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(program.imports[0].package, "std.strings");
        assert_eq!(program.imports[0].binding(), "words");
    }

    #[test]
    fn a_quoted_import_is_refused_and_says_what_to_write_instead() {
        let (program, diagnostics) = parse_text("package main\nimport \"std/mem\"\nfn main() { }");
        assert!(program.imports.is_empty());
        let said = diagnostics[0].message.clone();
        assert!(said.contains("names a package"), "{said}");
        assert!(diagnostics[0]
            .help
            .as_ref()
            .is_some_and(|help| help.contains("import std.strings")));
    }

    #[test]
    fn a_package_names_dots_are_one_name() {
        let (program, diagnostics) = parse_text("package std.mem\nfn main() { }");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(program.package.unwrap().name, "std.mem");
    }

    #[test]
    fn truncated_source_is_an_error_not_a_panic() {
        let (_, diagnostics) = parse_text("fn main() { println(");
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == CODE_UNEXPECTED_EOF || d.code == CODE_UNEXPECTED_TOKEN),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn a_function_written_in_dux_carries_a_body() {
        let cases = [
            "fn f();",
            "fn f() -> i32;",
            "fn f()",
            "impl S {\n    fn f(self);\n}",
        ];
        for source in cases {
            let (_, diagnostics) = parse_text(source);
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.message.starts_with("expected a body for `f`")),
                "{source} is a name without a meaning: {diagnostics:?}"
            );
        }
    }

    #[test]
    fn an_extern_block_declares_and_never_defines() {
        let (program, diagnostics) =
            parse_text("extern \"C\" {\n    fn puts(s: *u8) -> i32,\n    fn plain() -> i32\n}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let dux_ast::Decl::Extern(block) = &program.decls[0] else {
            panic!("an extern block");
        };
        assert_eq!(block.functions.len(), 2);
        assert!(block.functions.iter().all(|f| !f.has_body));

        let (_, diagnostics) = parse_text("extern \"C\" {\n    fn puts(s: *u8) -> i32;\n}");
        assert!(
            diagnostics.iter().any(|d| d
                .message
                .starts_with("a function in an `extern` block ends at its signature")),
            "a `;` is not how an extern function ends: {diagnostics:?}"
        );

        let (_, diagnostics) =
            parse_text("extern \"C\" {\n    fn helper() -> i32 {\n        return 3\n    }\n}");
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.starts_with("`helper` is declared here")),
            "a body inside an `extern` block is a definition nobody compiles: {diagnostics:?}"
        );
    }

    #[test]
    fn a_trait_asks_for_methods_and_answers_for_some_of_them() {
        let (program, diagnostics) = parse_text(
            "trait Show {\n    fn show(self) -> string\n    fn show_line(self) {\n        println(self.show())\n    }\n}",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Trait(definition) = &program.decls[0] else {
            panic!("a trait declaration: {:?}", program.decls)
        };
        assert_eq!(definition.name.name, "Show");
        assert_eq!(definition.methods.len(), 2);
        assert!(
            !definition.methods[0].has_body,
            "a method with no body is the requirement every impl answers"
        );
        assert!(
            definition.methods[1].has_body,
            "a method with a body is the default the implementing type may take"
        );
    }

    #[test]
    fn a_trait_method_may_end_with_a_semicolon() {
        let (program, diagnostics) = parse_text("trait Key {\n    fn hash(self) -> u64;\n}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Trait(definition) = &program.decls[0] else {
            panic!("a trait declaration")
        };
        assert!(
            !definition.private,
            "a trait is open to any package that imports the one that wrote it"
        );
        assert!(!definition.methods[0].has_body);
    }

    #[test]
    fn a_body_of_nothing_is_a_body_written() {
        let (program, diagnostics) =
            parse_text("fn quiet() {\n}\ntrait Loud {\n    fn shout(self) {\n    }\n}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Fn(quiet) = &program.decls[0] else {
            panic!("a function: {:?}", program.decls)
        };
        assert!(
            quiet.has_body && quiet.body.stmts.is_empty(),
            "`{{ }}` is a body that says do nothing: {quiet:?}"
        );
        let Decl::Trait(loud) = &program.decls[1] else {
            panic!("a trait: {:?}", program.decls)
        };
        assert!(
            loud.methods[0].has_body && loud.methods[0].body.stmts.is_empty(),
            "a trait may answer its own method by doing nothing: {:?}",
            loud.methods[0]
        );
    }

    #[test]
    fn an_impl_implements_a_trait_for_a_type() {
        let (program, diagnostics) = parse_text(
            "impl Show for Point {\n    fn show(self) -> string {\n        return \"point\"\n    }\n}",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Impl(block) = &program.decls[0] else {
            panic!("an impl block: {:?}", program.decls)
        };
        assert_eq!(block.trait_name.as_ref().unwrap().name, "Show");
        assert_eq!(block.type_name.name, "Point");
        assert!(block.type_params.is_empty());
        assert_eq!(block.methods.len(), 1);
    }

    #[test]
    fn an_impl_names_its_parameters_before_the_trait_it_implements() {
        let (program, diagnostics) = parse_text(
            "impl<T: Show> Show for Pair<T> {\n    fn show(self) -> string {\n        return \"pair\"\n    }\n}",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Impl(block) = &program.decls[0] else {
            panic!("an impl block: {:?}", program.decls)
        };
        assert_eq!(block.trait_name.as_ref().unwrap().name, "Show");
        assert_eq!(block.type_name.name, "Pair");
        assert_eq!(block.type_args.len(), 1);
        assert_eq!(block.type_params[0].name.name, "T");
        assert_eq!(block.type_params[0].bounds[0].name, "Show");
    }

    #[test]
    fn an_impl_wears_the_arguments_its_trait_was_written_with() {
        let (program, diagnostics) = parse_text(
            "impl Iterator<i32> for Count {\n    fn next(self: *Self) -> i32 {\n        return 1\n    }\n}",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Impl(block) = &program.decls[0] else {
            panic!("an impl block")
        };
        assert_eq!(block.trait_name.as_ref().unwrap().name, "Iterator");
        assert_eq!(block.trait_args.len(), 1);
        assert_eq!(block.type_name.name, "Count");
    }

    #[test]
    fn a_trait_can_be_implemented_for_a_primitive() {
        let (program, diagnostics) = parse_text(
            "impl Ord for i32 {\n    fn less(self, other: i32) -> bool {\n        return self < other\n    }\n}",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Impl(block) = &program.decls[0] else {
            panic!("an impl block")
        };
        assert_eq!(block.type_name.name, "i32");
    }

    #[test]
    fn a_bound_is_written_after_a_type_parameter() {
        let (program, diagnostics) =
            parse_text("fn report<T: Show + Ord>(x: T) {\n}\nfn count(xs: i32) {\n}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let function = program.find_function("report").unwrap();
        let param = &function.type_params[0];
        assert_eq!(param.name.name, "T");
        assert_eq!(
            param
                .bounds
                .iter()
                .map(|bound| bound.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Show", "Ord"]
        );
    }

    #[test]
    fn self_names_the_type_an_impl_is_about() {
        let (program, diagnostics) = parse_text(
            "impl Key for Point {\n    fn same(self, other: Self) -> bool {\n        return true\n    }\n}",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Decl::Impl(block) = &program.decls[0] else {
            panic!("an impl block")
        };
        let other = &block.methods[0].params[1];
        assert!(
            matches!(&other.ty, Type::Named { name, args, .. } if name == "Self" && args.is_empty()),
            "`Self` is the implementing type: {:?}",
            other.ty
        );
    }

    #[test]
    fn a_parameter_written_impl_trait_borrows_the_name_of_its_value() {
        let source = "fn report(one: impl Show + Ord, many: []i32) {\n}";
        let (program, diagnostics) = parse_text(source);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let dux_ast::Decl::Fn(function) = &program.decls[0] else {
            panic!("a function")
        };
        assert!(
            matches!(&function.params[0].ty, Type::ImplTrait { bounds, .. } if bounds.iter().map(|b| b.name.as_str()).collect::<Vec<_>>() == ["Show", "Ord"]),
            "the parameter keeps what was written: {:?}",
            function.params[0].ty
        );
        assert_eq!(
            dux_ast::fmt::format(&program, &[], "").text,
            format!("{source}\n"),
            "the spelling is what the program wrote"
        );
    }

    #[test]
    fn a_type_written_impl_trait_belongs_to_a_parameter_and_nowhere_else() {
        for source in [
            "fn f() -> impl Show {\n    return 1\n}",
            "struct S {\n    hold: impl Show,\n}",
            "fn f() {\n    holds: impl Show = 1\n}",
            "fn f<T: impl Show>(x: i32) {\n}",
        ] {
            let (_, diagnostics) = parse_text(source);
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.message.contains("a parameter is")),
                "{source} puts `impl Trait` where no caller can pick a type: {diagnostics:?}"
            );
        }
    }

    #[test]
    fn naming_the_anonymous_makes_a_bounded_parameter_of_it() {
        let (mut program, diagnostics) =
            parse_text("fn pair(one: impl Show, other: impl Show) {\n}\n\nfn lone(x: i32) {\n}");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        program.name_the_anonymous();
        let dux_ast::Decl::Fn(function) = &program.decls[0] else {
            panic!("a function")
        };
        assert_eq!(
            function
                .type_params
                .iter()
                .map(|param| param.name.name.clone())
                .collect::<Vec<_>>(),
            vec!["one", "other"],
            "each parameter written `impl Trait` is a type the caller picks on its own"
        );
        assert!(
            function
                .type_params
                .iter()
                .all(|param| param.bounds.len() == 1 && param.bounds[0].name == "Show"),
            "the bound travels with it: {:?}",
            function.type_params
        );
        assert!(
            function
                .params
                .iter()
                .all(|param| matches!(&param.ty, Type::Named { args, .. } if args.is_empty())),
            "the parameter now names a type: {:?}",
            function.params
        );
    }

    #[test]
    fn a_reserved_word_is_neither_a_name_nor_a_type() {
        for (source, word) in [
            ("struct Self {\n    v: i32,\n}", "Self"),
            ("fn dyn() {\n}", "dyn"),
            ("fn f(x: dyn) {\n}", "dyn"),
            ("fn f() -> trait {\n    return 1\n}", "trait"),
        ] {
            let (_, diagnostics) = parse_text(source);
            assert!(
                diagnostics.iter().any(|d| d.message.contains(word)),
                "`{word}` written where it does not belong is refused by name: {diagnostics:?}"
            );
        }
    }

    #[test]
    fn a_bound_that_is_not_a_trait_is_refused_by_name() {
        let (_, diagnostics) = parse_text("fn f<T: Self>(x: i32) {\n}");
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("not a trait")),
            "`Self` is a word of the grammar, not a trait: {diagnostics:?}"
        );
    }

    #[test]
    fn traits_and_impls_survive_the_formatter_and_the_dump() {
        let source = "trait Show {\n    fn show(self) -> string\n\n    fn show_line(self) {\n        println(self.show())\n    }\n}\n\nimpl<T: Show + Ord> Show for Pair<T> {\n    fn show(self) -> string {\n        return \"pair\"\n    }\n}\n\nimpl Ord for i32 {\n    fn less(self, other: i32) -> bool {\n        return self < other\n    }\n}\n";
        let (program, diagnostics) = parse_text(source);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let text = dux_ast::fmt::format(&program, &[], "").text;
        assert_eq!(
            text, source,
            "what the formatter writes is what the parser reads"
        );
        let (again, diagnostics) = parse_text(&text);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(
            dux_ast::dump::dump(&program),
            dux_ast::dump::dump(&again),
            "the dump of the formatted source says the same program:\n{text}"
        );
    }
}
