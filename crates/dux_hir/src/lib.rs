//! Name resolution: the pass DESIGN 6.1 places between the AST and the typed HIR.
//!
//! The resolver answers one question per identifier use: which declaration does
//! this name refer to? It reports what it can prove wrong — undeclared names,
//! duplicate definitions, calls with the wrong number of arguments, a missing
//! or malformed `main` — and deliberately stays silent about everything a
//! later milestone owns: fields and methods (M3), patterns beyond binding
//! names (M4), generics (M5), imported C namespaces (M6) and every type
//! annotation. Silence is the contract: no normative example may gain a
//! diagnostic here, because `--emit=ast` and `check` run on the whole corpus.

use dux_ast::{
    Block, Decl, Expr, FnDecl, ForKind, Imports, InterpolationPart, Program, Scoped, Stmt, Type,
};
use dux_diag::{code, similar_name, Diagnostic};
use dux_source::Span;
use names::{argument_names, parameter_names};
use rayon::prelude::*;
use std::collections::HashMap;

mod names;
pub mod sums;
pub mod traits;
pub mod ty;

pub use ty::check;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callable {
    /// A `fn` written out: how many parameters it was written with, and how
    /// many of them a call must answer — the rest were written with a default.
    Function {
        params: usize,
        required: usize,
    },
    Opaque,
}

/// How many of a function's parameters a call must write: the ones before the
/// first written with a default, since a default is only written last.
pub fn needed(function: &FnDecl) -> usize {
    function
        .params
        .iter()
        .take_while(|param| param.default.is_none())
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Namespace,
    /// A trait: a name a bound and an `impl` both answer to.
    Trait,
    Callable(Callable),
}

#[derive(Clone, Debug)]
pub struct Resolution {
    pub diagnostics: Vec<Diagnostic>,
}

/// Resolve names over a program that reached no packages: every name means
/// what it says where it was written.
pub fn resolve(program: &Program) -> Resolution {
    let mut program = program.clone();
    resolve_imports(&mut program, &Imports::default())
}

/// Resolve a program whose files reached their packages (D53). An import binds
/// a word in the file that wrote it and nowhere else, so a name written
/// through that word is settled to the package it belongs to before anything
/// reads the names, and a file that says a package word it never wrote is
/// answered where it wrote it.
pub fn resolve_imports(program: &mut Program, imports: &Imports) -> Resolution {
    let (mut resolution, settled) = {
        let (names, mut complaints) = Names::gather(program, imports);
        let (said, filed) = names.read_bodies();
        complaints.extend(said);
        (
            Resolution {
                diagnostics: complaints,
            },
            filed,
        )
    };
    resolution
        .diagnostics
        .extend(program.settle_qualifiers(imports, &settled));
    resolution.diagnostics.extend(traits::check(program));
    resolution
}

/// The names every program starts with, before it declares a word of its own.
pub const UNIVERSE: &[&str] = &[
    "print",
    "println",
    "make",
    "makes",
    "free",
    "hash",
    "context",
    "assert",
    "assert_always",
    "panic",
    "Some",
    "None",
    "Ok",
    "Err",
];

const PRIMITIVES: &[&str] = &[
    "bool", "byte", "i8", "i16", "i32", "i64", "isize", "u8", "u16", "u32", "u64", "usize", "f32",
    "f64", "int", "uint", "long", "float", "rune", "char", "string", "rawptr",
];

/// What the program declares, before a single body is read: every name it
/// holds, where each was first written, and the signature behind each callable.
/// What a body says cannot change what the program declared, which is why every
/// body is read against one of these, and why they can be read at the same time.
struct Names<'a> {
    program: &'a Program,
    top_level: HashMap<String, Declared>,
    /// The signature behind each callable name, so a call with the wrong
    /// number of arguments can name the parameter it is missing.
    signatures: HashMap<String, &'a FnDecl>,
    /// What the files reached: the words each file wrote for a package (D53).
    imports: Imports,
}

/// One declaration read against those names. What the read finds goes into
/// `diagnostics`; nothing else about it is of interest to another declaration.
struct Resolver<'a> {
    names: &'a Names<'a>,
    scopes: Vec<Vec<String>>,
    diagnostics: Vec<Diagnostic>,
    /// The module whose body is being read, written the way a use would write
    /// it. Inside `mod math` a name means the module's own first, which is how
    /// `sqrt` gets to be `math.sqrt` without the file saying so every time.
    home: std::sync::Arc<str>,
    /// The parameters of the function being read, while its defaults are read.
    /// A default cannot name one: the call has not supplied it yet.
    owed: Vec<String>,
    /// The package words the walk sent to the package they belong to, and what
    /// each is filed under. The walk over the tree rewrites them afterwards.
    settled: Vec<(Span, String)>,
    /// The heads read as package words already, so the walk does not look for
    /// a name it knows the file reached for a package.
    reaching: Vec<Span>,
}

/// A name the program declares: what it means, and where the program first
/// wrote it, which is where a second definition is shown the place it stepped on.
#[derive(Clone, Copy)]
struct Declared {
    item: Item,
    span: Span,
}

/// What one declaration says it names, before anything has been decided about
/// whether that name was already taken.
struct Spelled<'a> {
    name: String,
    span: Span,
    /// The declaration whose shape the checker needs for a call: a `fn` only.
    function: Option<&'a dux_ast::FnDecl>,
    what: What,
}

/// The shape a declaration gave its name, as far as looking at the declaration
/// alone can say.
enum What {
    Function { params: usize, required: usize },
    Opaque,
    Namespace,
    Trait,
    Module,
}

impl<'a> Spelled<'a> {
    fn spell(entry: &Scoped<'a>) -> Vec<Self> {
        let home = &*entry.home;
        let named = |name: &str| format!("{home}{name}");
        match entry.decl {
            Decl::Fn(function) => vec![Spelled {
                name: named(&function.name.name),
                span: function.name.span,
                function: Some(function),
                what: What::Function {
                    params: function.params.len(),
                    required: needed(function),
                },
            }],
            Decl::Extern(block) => block
                .functions
                .iter()
                .map(|function| Spelled {
                    name: named(&function.name.name),
                    span: function.name.span,
                    function: None,
                    what: What::Opaque,
                })
                .collect(),
            Decl::Struct(decl) => vec![Spelled {
                name: named(&decl.name.name),
                span: decl.name.span,
                function: None,
                what: What::Namespace,
            }],
            Decl::Enum(decl) => vec![Spelled {
                name: named(&decl.name.name),
                span: decl.name.span,
                function: None,
                what: What::Namespace,
            }],
            Decl::TypeAlias(decl) => vec![Spelled {
                name: named(&decl.name.name),
                span: decl.name.span,
                function: None,
                what: What::Namespace,
            }],
            Decl::Trait(decl) => vec![Spelled {
                name: named(&decl.name.name),
                span: decl.name.span,
                function: None,
                what: What::Trait,
            }],
            Decl::Const(decl) => vec![Spelled {
                name: named(&decl.name.name),
                span: decl.name.span,
                function: None,
                what: What::Opaque,
            }],
            Decl::Global(decl) => vec![Spelled {
                name: named(&decl.name.name),
                span: decl.name.span,
                function: None,
                what: What::Opaque,
            }],
            Decl::Namespace(decl) => vec![Spelled {
                name: named(&decl.name.name),
                span: decl.name.span,
                function: None,
                what: What::Module,
            }],
            Decl::Impl(_) | Decl::Error { .. } => Vec::new(),
        }
    }
}

impl<'a> Names<'a> {
    /// Every name the program declares, in the order the program wrote them,
    /// and what the shape of the program says about each. What a declaration
    /// steps on another's name earns is told here, in declaration order.
    fn gather(program: &'a Program, imports: &Imports) -> (Names<'a>, Vec<Diagnostic>) {
        let mut names = Names {
            program,
            top_level: HashMap::new(),
            signatures: HashMap::new(),
            imports: imports.clone(),
        };
        let mut complaints = Vec::new();
        names.collect(&mut complaints);
        names.check_main(&mut complaints);
        (names, complaints)
    }

    /// Read every declaration. What one declaration names does not depend on
    /// what another says, so they are read on more than one thread and what
    /// they say is joined back in the order the program wrote them — the same
    /// order one pair of hands would have said them in, which is what the
    /// pinned reports of a program hold duxc to (D56).
    fn read_bodies(&'a self) -> (Vec<Diagnostic>, Vec<(Span, String)>) {
        let declarations = self.program.scoped();
        let read: Vec<(Vec<Diagnostic>, Vec<(Span, String)>)> = declarations
            .par_iter()
            .map(|scoped| {
                let mut one = Resolver::at(self, scoped.home.clone());
                one.declaration(scoped.decl);
                (one.diagnostics, one.settled)
            })
            .collect();
        let mut diagnostics = Vec::new();
        let mut settled = Vec::new();
        for (said, filed) in read {
            diagnostics.extend(said);
            settled.extend(filed);
        }
        (diagnostics, settled)
    }
}

impl<'a> Resolver<'a> {
    fn at(names: &'a Names<'a>, home: std::sync::Arc<str>) -> Resolver<'a> {
        Resolver {
            names,
            scopes: Vec::new(),
            diagnostics: Vec::new(),
            home,
            owed: Vec::new(),
            settled: Vec::new(),
            reaching: Vec::new(),
        }
    }

    /// Everything one declaration has to say: its names, its defaults, and the
    /// names its body reaches.
    fn declaration(&mut self, decl: &Decl) {
        match decl {
            Decl::Fn(function) => {
                self.shape_of_defaults(
                    function,
                    true,
                    &function.name.name,
                    "leave the default out",
                );
                self.function(function);
            }
            Decl::Impl(impl_block) => {
                self.scopes.push(Vec::new());
                for parameter in &impl_block.type_params {
                    self.bind(&parameter.name.name);
                }
                for method in &impl_block.methods {
                    // A method of `impl Trait for Type` answers to the
                    // trait, and it is the trait that says what a call
                    // owes; a default written here would be invisible to
                    // a call made through the trait.
                    let may_default = impl_block.trait_name.is_none()
                        && impl_block.type_params.is_empty()
                        && method.type_params.is_empty();
                    let place = format!(
                        "{}.{name}",
                        impl_block.type_name.name,
                        name = method.name.name
                    );
                    self.shape_of_defaults(
                        method,
                        may_default,
                        &place,
                        "leave the default out: the trait says what a call owes",
                    );
                    self.function(method);
                }
                self.scopes.pop();
            }
            Decl::Trait(definition) => {
                self.scopes.push(Vec::new());
                for parameter in &definition.type_params {
                    self.bind(&parameter.name.name);
                }
                for method in &definition.methods {
                    let place = format!("{}.{name}", definition.name.name, name = method.name.name);
                    self.shape_of_defaults(
                            method,
                            false,
                            &place,
                            "leave the default out: a trait writes no body, which is where what a call leaves out comes from",
                        );
                    self.function(method);
                }
                self.scopes.pop();
            }
            Decl::Extern(block) => {
                for function in &block.functions {
                    self.shape_of_defaults(
                            function,
                            false,
                            &function.name.name,
                            "leave the default out: a C function takes the arguments C wrote it to take",
                        );
                }
            }
            Decl::Const(decl) => self.expr(&decl.value),
            Decl::Global(decl) => {
                if let Some(value) = &decl.value {
                    self.expr(value);
                }
            }
            Decl::Struct(record) => {
                self.shape_of_field_defaults(record);
                self.field_defaults(record);
            }
            _ => {}
        }
    }
}

impl<'a> Names<'a> {
    fn collect(&mut self, complaints: &mut Vec<Diagnostic>) {
        for name in UNIVERSE {
            self.top_level.insert(
                name.to_string(),
                Declared {
                    item: Item::Callable(Callable::Opaque),
                    // A name the universe brings has no place in this
                    // program's text to point at.
                    span: Span::default(),
                },
            );
        }
        for name in PRIMITIVES {
            self.top_level.insert(
                name.to_string(),
                Declared {
                    item: Item::Namespace,
                    span: Span::default(),
                },
            );
        }
        // An import binds a word in the file that wrote it and nowhere else,
        // so it registers nothing here: what a file reaches is read at the
        // names it wrote, and the package's own word arrives with the package.
        //
        // Every declaration spells its own qualified name, and spelling it needs
        // nothing from any other declaration, so the nine thousand names of a big
        // program are spelled on every core. What a name *means* — whether
        // something was already called that, and what is told about it when it is
        // — is settled afterwards, one declaration at a time in the order the
        // program wrote them, so a program with two of one name is told about the
        // same two definitions in the same order however the spelling was spread.
        let spelled: Vec<Vec<Spelled>> = self
            .program
            .scoped()
            .into_par_iter()
            .map(|entry| Spelled::spell(&entry))
            .collect();
        for one in spelled.iter().flatten() {
            let Spelled {
                name,
                span,
                function,
                what,
            } = one;
            if let Some(function) = function {
                self.signatures.insert(name.clone(), function);
            }
            match what {
                What::Function { params, required } => self.declare(
                    name,
                    Item::Callable(Callable::Function {
                        params: *params,
                        required: *required,
                    }),
                    *span,
                    complaints,
                ),
                What::Opaque => {
                    self.declare(name, Item::Callable(Callable::Opaque), *span, complaints)
                }
                What::Namespace => self.declare(name, Item::Namespace, *span, complaints),
                What::Trait => self.declare(name, Item::Trait, *span, complaints),
                What::Module => self.namespace(name, *span, complaints),
            }
        }
    }

    /// A namespace is one thing however often it is named: the import that
    /// asked for it and the module that carries it are the same `mod`.
    fn namespace(&mut self, name: &str, span: Span, complaints: &mut Vec<Diagnostic>) {
        if matches!(
            self.top_level.get(name).map(|found| found.item),
            Some(Item::Namespace)
        ) {
            return;
        }
        self.declare(name, Item::Namespace, span, complaints);
    }

    fn declare(&mut self, name: &str, item: Item, span: Span, complaints: &mut Vec<Diagnostic>) {
        use std::collections::hash_map::Entry;
        if name == "_" {
            return;
        }
        let written = name.rsplit('.').next().unwrap_or(name);
        // What a name means and where it was first written are kept together:
        // a big program declares nine thousand names, and looking the same name
        // up in two tables to say one thing about it is nine thousand walks too
        // many. The newest spelling is what the name means — as it has always
        // been — and the place kept is where the program first wrote it, so a
        // name defined three times still points at the first of them.
        match self.top_level.entry(name.to_string()) {
            Entry::Vacant(who) => {
                who.insert(Declared { item, span });
            }
            Entry::Occupied(already) => {
                let first = already.get().span;
                already.into_mut().item = item;
                // A name the universe brings is the one a program may write for
                // its own; the driver tells where that swap leaves the prelude.
                if UNIVERSE.contains(&name) || PRIMITIVES.contains(&name) {
                    return;
                }
                complaints.push(
                    Diagnostic::error(
                        code::DUPLICATE_DEFINITION,
                        format!("the name `{written}` is defined more than once"),
                    )
                    .with_span(span)
                    .with_label(format!("`{written}` defined again here"))
                    .with_related(first, format!("previous definition of `{written}` here")),
                );
            }
        }
    }

    fn check_main(&self, complaints: &mut Vec<Diagnostic>) {
        let Some(main) = self.program.find_function("main") else {
            complaints.push(
                Diagnostic::error(
                    code::NO_MAIN,
                    "`main` not found in the package built as a program",
                )
                .with_note("the entry point is `fn main()`, in the file named on the command line")
                .with_help("write `fn main() { .. }`"),
            );
            return;
        };
        if !main.params.is_empty() {
            complaints.push(
                Diagnostic::error(
                    code::BAD_MAIN_SIGNATURE,
                    format!(
                        "`fn main()` takes no parameters, but this one takes {}",
                        main.params.len()
                    ),
                )
                .with_span(main.name.span)
                .with_label("`main` is called by the program start, which hands it nothing")
                .with_help("remove the parameters, or read what the program was started with from the environment"),
            );
        }
        if let Some(return_ty) = &main.return_ty {
            let ok =
                matches!(return_ty, Type::Named { name, .. } if name == "i32" || name == "i64");
            if !ok {
                complaints.push(
                    Diagnostic::error(
                        code::BAD_MAIN_SIGNATURE,
                        format!(
                            "`fn main()` returns nothing or `i32`, not `{}`",
                            return_ty.spelled()
                        ),
                    )
                    .with_span(return_ty.span())
                    .with_label("an exit code is an `i32`")
                    .with_help("write `-> i32`, or leave the return type off entirely"),
                );
            }
        }
    }
}

impl<'a> Resolver<'a> {
    /// A default is written where the function is written, and a call leaves
    /// out the end of its argument list. That fixes where a default may go:
    /// last in the list, and only where a body is written to make the value.
    fn shape_of_defaults(
        &mut self,
        function: &FnDecl,
        may_default: bool,
        place: &str,
        reason: &str,
    ) {
        let written = function
            .params
            .iter()
            .find(|parameter| parameter.default.is_some());
        if !may_default {
            let Some(parameter) = written else { return };
            self.diagnostics.push(
                Diagnostic::error(
                    code::DEFAULT_ARGUMENT,
                    format!("`{place}` takes every argument its list names"),
                )
                .with_span(parameter.span)
                .with_label("no default may be written here")
                .with_help(reason),
            );
            return;
        }
        if !function.type_params.is_empty() && written.is_some() {
            self.diagnostics.push(
                Diagnostic::error(
                    code::DEFAULT_ARGUMENT,
                    format!("`{place}` is written with type parameters and a default argument",),
                )
                .with_span(function.name.span)
                .with_label("a function written this way takes every argument its list names")
                .with_help("leave the default out, or write the function without type parameters"),
            );
            return;
        }
        if let Some(first) = function.params.first() {
            if first.name.name == "self" && first.default.is_some() {
                self.diagnostics.push(
                    Diagnostic::error(
                        code::DEFAULT_ARGUMENT,
                        format!("`{place}` is a receiver, which is never left out"),
                    )
                    .with_span(first.span)
                    .with_label("a receiver is written before the dot")
                    .with_help("leave the default out"),
                );
            }
        }
        let mut earlier: Option<&dux_ast::Param> = None;
        for parameter in &function.params {
            match &parameter.default {
                Some(_) => earlier = Some(parameter),
                None => {
                    let Some(written) = earlier else { continue };
                    self.diagnostics.push(
                        Diagnostic::error(
                            code::DEFAULT_ARGUMENT,
                            format!(
                                "`{place}` has `{}` written without a default after `{}`",
                                parameter.name.name, written.name.name
                            ),
                        )
                        .with_span(parameter.span)
                        .with_label("this parameter has nothing to stand in for it")
                        .with_related(
                            written.span,
                            format!("`{}` was written with a default here", written.name.name),
                        )
                        .with_help(
                            "a call leaves out the end of its argument list, so a default is only written on the last parameters",
                        ),
                    );
                }
            }
        }
    }

    /// A default stands where the record was written, and a record value
    /// leaves the field out: that is open to any field of a plain `struct`.
    /// A generic `struct` is refused one, the way a generic function is —
    /// the value a default makes must answer to the field's own type, and a
    /// type parameter has not been said yet.
    fn shape_of_field_defaults(&mut self, record: &dux_ast::StructDecl) {
        let Some(field) = record.fields.iter().find(|field| field.default.is_some()) else {
            return;
        };
        if record.type_params.is_empty() {
            return;
        }
        self.diagnostics.push(
            Diagnostic::error(
                code::DEFAULT_ARGUMENT,
                format!(
                    "`{}` is written with type parameters and a default field",
                    record.name.name
                ),
            )
            .with_span(field.span)
            .with_label("a default cannot answer to a type parameter that has not been said")
            .with_help("leave the default out"),
        );
    }

    /// The defaults a `struct` writes are read where the record was written:
    /// they may name a constant, a global, or a call, but not another field —
    /// the record value has not made them yet.
    fn field_defaults(&mut self, record: &dux_ast::StructDecl) {
        if record.fields.iter().all(|field| field.default.is_none()) {
            return;
        }
        self.scopes.push(Vec::new());
        for field in &record.fields {
            if let Some(value) = &field.default {
                self.expr(value);
            }
        }
        self.scopes.pop();
    }

    fn function(&mut self, function: &FnDecl) {
        self.scopes.push(Vec::new());
        for parameter in &function.type_params {
            self.bind(&parameter.name.name);
        }
        // A default stands where the function was written, before any call has
        // supplied anything: what is written in it is named from outside the
        // parameter list, not from inside it.
        let owed = std::mem::take(&mut self.owed);
        if function
            .params
            .iter()
            .any(|parameter| parameter.default.is_some())
        {
            self.owed = function
                .params
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect();
            for parameter in &function.params {
                if let Some(value) = &parameter.default {
                    self.expr(value);
                }
            }
        }
        self.owed = owed;
        for (index, parameter) in function.params.iter().enumerate() {
            if function.params[..index]
                .iter()
                .any(|earlier| earlier.name.name == parameter.name.name)
            {
                let earlier = &function.params[..index]
                    .iter()
                    .find(|earlier| earlier.name.name == parameter.name.name)
                    .expect("an earlier parameter carries this name");
                self.diagnostics.push(
                    Diagnostic::error(
                        code::DUPLICATE_DEFINITION,
                        format!(
                            "the parameter name `{}` is used more than once",
                            parameter.name.name
                        ),
                    )
                    .with_span(parameter.name.span)
                    .with_label(format!("`{}` given a second time", parameter.name.name))
                    .with_related(
                        earlier.name.span,
                        format!("previous use of `{}`", parameter.name.name),
                    ),
                );
            }
            self.bind(&parameter.name.name);
        }
        self.block(&function.body);
        self.scopes.pop();
    }

    fn block(&mut self, block: &Block) {
        self.scopes.push(Vec::new());
        for stmt in &block.stmts {
            self.stmt(stmt);
        }
        self.scopes.pop();
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Binding { name, value, .. } => {
                if let Some(value) = value {
                    self.expr(value);
                }
                self.bind(&name.name);
            }
            Stmt::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            Stmt::Expr { expr, .. } => self.expr(expr),
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
            Stmt::Defer { stmt, .. } => self.stmt(stmt),
            Stmt::Block { block, .. } => self.block(block),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.condition(cond, then_branch);
                if let Some(other) = else_branch.as_deref() {
                    self.stmt(other);
                }
            }
            Stmt::Loop { body, .. } => self.block(body),
            Stmt::Match { subject, arms, .. } => {
                self.expr(subject);
                self.arms(arms);
            }
            Stmt::For { kind, body, .. } => match kind {
                ForKind::Condition { cond } => {
                    self.scopes.push(Vec::new());
                    let binders = self.condition_uses(cond);
                    self.bind_all(binders);
                    self.block(body);
                    self.scopes.pop();
                }
                ForKind::ThreeClause { init, cond, step } => {
                    self.scopes.push(Vec::new());
                    self.stmt(init);
                    let binders = self.condition_uses(cond);
                    self.bind_all(binders);
                    self.stmt(step);
                    self.block(body);
                    self.scopes.pop();
                }
                ForKind::In {
                    index,
                    value,
                    iterable,
                } => {
                    self.expr(iterable);
                    self.scopes.push(Vec::new());
                    if let Some(index) = index {
                        self.bind(&index.name);
                    }
                    self.bind(&value.name);
                    self.block(body);
                    self.scopes.pop();
                }
            },
            Stmt::Error { .. } => {}
        }
    }

    fn condition(&mut self, cond: &Expr, then_branch: &Block) {
        self.scopes.push(Vec::new());
        let binders = self.condition_uses(cond);
        self.bind_all(binders);
        for stmt in &then_branch.stmts {
            self.stmt(stmt);
        }
        self.scopes.pop();
    }

    fn condition_uses(&mut self, cond: &Expr) -> Vec<String> {
        match cond {
            Expr::CondBinding { pattern, value, .. } => {
                self.expr(value);
                pattern
                    .binders()
                    .into_iter()
                    .map(|name| name.name)
                    .collect()
            }
            other => {
                self.expr(other);
                Vec::new()
            }
        }
    }

    /// Each arm sees its own scope: what its pattern binds lives only in the arm.
    fn arms(&mut self, arms: &[dux_ast::MatchArm]) {
        for arm in arms {
            self.scopes.push(Vec::new());
            self.bind_all(
                arm.pattern
                    .binders()
                    .into_iter()
                    .map(|name| name.name)
                    .collect(),
            );
            if let Some(guard) = &arm.guard {
                self.expr(guard);
            }
            match &arm.body {
                dux_ast::MatchBody::Expr(expr) => self.expr(expr),
                dux_ast::MatchBody::Block(block) => self.block(block),
                dux_ast::MatchBody::Stmt(stmt) => self.stmt(stmt),
            }
            self.scopes.pop();
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Ident { name, span } => {
                if !self.reaching.contains(span) {
                    self.use_name(name, *span);
                }
            }
            Expr::Call { callee, args, .. } => {
                let arity = match callee.as_ref() {
                    Expr::Ident { name, span } => {
                        self.use_name(name, *span);
                        self.callable(name)
                    }
                    Expr::Field { base, .. } => {
                        self.settle_head(base);
                        self.expr(base);
                        Callable::Opaque
                    }
                    other => {
                        self.expr(other);
                        Callable::Opaque
                    }
                };
                for arg in args {
                    self.expr(arg);
                }
                if let Callable::Function { params, required } = arity {
                    let written = callee_name(callee.as_ref());
                    if (args.len() < required || args.len() > params)
                        && !args.iter().any(|a| matches!(a, Expr::Error { .. }))
                    {
                        self.diagnostics.push(self.arity_mismatch(
                            written.clone(),
                            params,
                            required,
                            args,
                            expr.span(),
                        ));
                    }
                    for complaint in
                        argument_names(&written, &parameter_names(self.signature(&written)), args)
                    {
                        self.diagnostics.push(complaint);
                    }
                }
            }
            Expr::Field { base, .. } => {
                self.settle_head(base);
                self.expr(base);
            }
            Expr::Index { base, index, .. } => {
                self.expr(base);
                self.expr(index);
            }
            Expr::Range { start, end, .. } => {
                if let Some(start) = start {
                    self.expr(start);
                }
                if let Some(end) = end {
                    self.expr(end);
                }
            }
            Expr::Member { base, .. } => self.expr(base),
            Expr::Try { operand, .. } => self.expr(operand),
            Expr::Chain { source, rest, .. } => {
                self.expr(source);
                self.expr(rest);
            }
            Expr::Held { .. } => {}
            Expr::Coalesce {
                held, otherwise, ..
            } => {
                self.expr(held);
                self.expr(otherwise);
            }
            Expr::Tuple { elements, .. } => {
                for element in elements {
                    self.expr(element);
                }
            }
            Expr::ArrayLiteral { elements, .. } => {
                for element in elements {
                    self.expr(element);
                }
            }
            Expr::RepeatedArray { value, len, .. } => {
                self.expr(value);
                self.expr(len);
            }
            Expr::Path { .. } => {}
            Expr::StructLiteral { fields, .. } => {
                for (_, value) in fields {
                    self.expr(value);
                }
            }
            Expr::CondBinding { pattern, value, .. } => {
                let _ = pattern;
                self.expr(value);
            }
            Expr::Match { subject, arms, .. } => {
                self.expr(subject);
                self.arms(arms);
            }
            Expr::InterpString { parts, .. } => {
                for part in parts {
                    if let InterpolationPart::Hole {
                        written: Some(written),
                        ..
                    } = part
                    {
                        self.expr(written);
                    }
                }
            }
            Expr::If {
                cond,
                then_arm,
                else_arm,
                ..
            } => {
                self.scopes.push(Vec::new());
                let binders = self.condition_uses(cond);
                self.bind_all(binders);
                self.expr(then_arm);
                self.scopes.pop();
                if let Some(else_arm) = else_arm {
                    self.expr(else_arm);
                }
            }
            Expr::Block { block, .. } => self.block(block),
            // A `fn` literal is normally lifted to a declaration of its own
            // before names are resolved. One that survives is a capture the
            // lift already told about: its body stays where its names are.
            Expr::FnLit { params, body, .. } => {
                self.scopes
                    .push(params.iter().map(|param| param.name.name.clone()).collect());
                self.block(body);
                self.scopes.pop();
            }
            Expr::Unary { operand, .. } => self.expr(operand),
            Expr::Binary { lhs, rhs, .. } => {
                self.expr(lhs);
                self.expr(rhs);
            }
            Expr::Cast { value, .. } => self.expr(value),
            // A type literal names types, and the resolver decides nothing
            // about types: `make(Option<rawptr>, 4)` binds nothing.
            Expr::TypeLit { .. } => {}
            Expr::Paren { inner, .. } => self.expr(inner),
            Expr::NamedArg { value, .. } => self.expr(value),
            Expr::Int { .. }
            | Expr::Float { .. }
            | Expr::Str { .. }
            | Expr::Char { .. }
            | Expr::Bool { .. }
            | Expr::Error { .. } => {}
        }
    }

    /// A name written before a dot reaches through a package when the file
    /// reached a package under that word and nothing it bound itself answers
    /// to it. Such a head is not a name to look for; an alias is settled to
    /// the package's own word, which is what the declaration is called by, and
    /// a package word the file never wrote is answered here.
    fn settle_head(&mut self, base: &Expr) {
        let Expr::Ident { name, span } = base else {
            return;
        };
        if self.bound(name) {
            return;
        }
        if self.names.imports.reaches(*span, name) {
            self.reaching.push(*span);
            if let Some(filed_under) = self.names.imports.settled(*span, name) {
                self.settled.push((*span, filed_under));
            }
            return;
        }
        if !self.names.imports.speaks(*span) {
            return;
        }
        let Some(package) = self.names.imports.name_of(name) else {
            return;
        };
        self.reaching.push(*span);
        self.diagnostics.push(
            Diagnostic::error(
                code::UNDECLARED,
                format!("`{name}` is a package this file did not import"),
            )
            .with_span(*span)
            .with_label("this file never wrote that import")
            .with_help(format!("write `import {package}` to reach it from here")),
        );
    }

    /// Whether the file has bound this word itself, as a parameter or a place.
    /// What the program files under a word of its own is not what a dot
    /// reaches through.
    fn bound(&self, name: &str) -> bool {
        self.scopes.iter().flatten().any(|bound| bound == name)
    }

    fn use_name(&mut self, name: &str, span: Span) {
        if self.owed.iter().any(|owed| owed == name) {
            self.diagnostics.push(
                Diagnostic::error(
                    code::DEFAULT_ARGUMENT,
                    format!("`{name}` is a parameter of the same function"),
                )
                .with_span(span)
                .with_label("the call has not supplied this parameter yet")
                .with_help("a default stands for what the call left out. it may name a constant, a global, or a call, but not another parameter"),
            );
            return;
        }
        if name == "_" || self.find(name).is_some() {
            return;
        }
        if name == "self" {
            self.diagnostics.push(
                Diagnostic::error(code::UNDECLARED, "`self` is not there in this function")
                    .with_span(span)
                    .with_label("this function was written without a receiver")
                    .with_help("write `fn name(self)` to take the value the method stands on"),
            );
            return;
        }
        let mut diagnostic = Diagnostic::error(
            code::UNDECLARED,
            format!("cannot find `{name}` in this scope"),
        )
        .with_span(span)
        .with_label("not found in this scope");
        if let Some(saying) = retired_word(name) {
            diagnostic = diagnostic.with_help(saying);
        } else if let Some(meant) = similar_name(name, self.reachable_names()) {
            diagnostic = diagnostic.with_help(format!(
                "a name that looks like `{name}` is in scope: `{meant}`"
            ));
        }
        self.diagnostics.push(diagnostic);
    }

    /// Every name the program could have meant here: what is bound around the
    /// use, and everything the program declares.
    fn reachable_names(&self) -> impl Iterator<Item = &str> {
        let bound = self.scopes.iter().flatten().map(String::as_str);
        let declared = self
            .names
            .top_level
            .keys()
            .map(String::as_str)
            .filter(|name| !name.contains('.') && !name.contains('/'));
        bound.chain(declared)
    }

    /// The signature a call reached, under the same name lookup the call used.
    fn signature(&self, name: &str) -> Option<&'a FnDecl> {
        for scope in self.scopes.iter().rev() {
            if scope.iter().any(|bound| bound == name) {
                return None;
            }
        }
        let home = format!("{}{name}", self.home);
        self.names
            .signatures
            .get(if self.home.is_empty() { name } else { &home })
            .or_else(|| self.names.signatures.get(name))
            .copied()
    }

    /// A call that gives too many or too few arguments says which argument the
    /// call site gets wrong, and names the parameter it stands or falls for.
    fn arity_mismatch(
        &self,
        written: String,
        params: usize,
        required: usize,
        args: &[Expr],
        span: Span,
    ) -> Diagnostic {
        let given = args.len();
        let said = format!(
            "{given} argument{} {} supplied",
            if given == 1 { "" } else { "s" },
            if given == 1 { "was" } else { "were" }
        );
        // Parameters written with a default may be left out, so a call owes
        // the ones written without one and may fill up to the whole list.
        let room = if required == params {
            format!("takes {}", dux_diag::counted(params, "argument"))
        } else if given > params {
            format!("takes at most {}", dux_diag::counted(params, "argument"))
        } else {
            format!(
                "needs {}, and takes at most {}",
                dux_diag::counted(required, "argument"),
                dux_diag::counted(params, "argument")
            )
        };
        let mut diagnostic =
            Diagnostic::error(code::WRONG_ARITY, format!("`{written}` {room}, but {said}"))
                .with_span(span);
        let signature = self.signature(&written);
        if given < required {
            let asked: Vec<String> = signature
                .map(|function| {
                    function.params[given..required]
                        .iter()
                        .map(|parameter| {
                            format!("{}: {}", parameter.name.name, parameter.ty.spelled())
                        })
                        .collect()
                })
                .unwrap_or_default();
            let label = match (asked.first(), asked.len()) {
                (Some(one), 1) => format!("argument #{} of type {} is missing", given + 1, one),
                (Some(_), count) => format!(
                    "{} {} missing",
                    dux_diag::counted(count, "argument"),
                    if count == 1 { "is" } else { "are" }
                ),
                (None, count) => format!(
                    "{} {} missing",
                    dux_diag::counted(count, "argument"),
                    if count == 1 { "is" } else { "are" }
                ),
            };
            diagnostic = diagnostic.with_label(label);
            if !asked.is_empty() {
                let word = if asked.len() == 1 {
                    "argument"
                } else {
                    "arguments"
                };
                diagnostic =
                    diagnostic.with_help(format!("provide the {word} `{}`", asked.join("`, `")));
            }
        } else {
            diagnostic = diagnostic
                .with_span(args[params].span())
                .with_label(format!("unexpected argument #{}", params + 1))
                .with_help(format!(
                    "`{written}` takes only {}, so leave the rest out",
                    dux_diag::counted(params, "argument")
                ));
        }
        if let Some(function) = signature {
            diagnostic =
                diagnostic.with_related(function.name.span, format!("`{written}` is defined here"));
        }
        diagnostic
    }

    fn find(&self, name: &str) -> Option<Item> {
        for scope in self.scopes.iter().rev() {
            if scope.iter().any(|bound| bound == name) {
                return Some(Item::Callable(Callable::Opaque));
            }
        }
        if !self.home.is_empty() {
            if let Some(item) = self.names.top_level.get(&format!("{}{name}", self.home)) {
                return Some(item.item);
            }
        }
        self.names.top_level.get(name).map(|found| found.item)
    }

    fn callable(&self, name: &str) -> Callable {
        for scope in self.scopes.iter().rev() {
            if scope.iter().any(|bound| bound == name) {
                return Callable::Opaque;
            }
        }
        let home = format!("{}{name}", self.home);
        let found = self
            .names
            .top_level
            .get(if self.home.is_empty() { name } else { &home })
            .or_else(|| self.names.top_level.get(name))
            .map(|found| found.item);
        match found {
            Some(Item::Callable(callable)) => callable,
            _ => Callable::Opaque,
        }
    }

    fn bind_all(&mut self, names: Vec<String>) {
        for name in names {
            self.bind(&name);
        }
    }

    fn bind(&mut self, name: &str) {
        if name == "_" {
            return;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(name.to_string());
        }
    }
}

fn callee_name(callee: &Expr) -> String {
    match callee {
        Expr::Ident { name, .. } => name.clone(),
        _ => "this expression".to_string(),
    }
}

/// The words allocation used to answer with. Neither is reserved — a program
/// that declares `new` or `del` for its own work is heard as itself — so this
/// answers only the program that called the word and bound nothing.
fn retired_word(name: &str) -> Option<&'static str> {
    match name {
        "new" => Some("there is no `new`: one cell is built by `make(T)`"),
        "del" => Some("there is no `del`: any owner is given back by `free(x)`"),
        _ => None,
    }
}
