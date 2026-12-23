//! The program-wide shape of the trait system: which traits exist, which
//! `impl`s answer them, and whether an `impl` is allowed to be written where
//! it was.
//!
//! These are the rules that need the whole program at once. A bound asking for
//! a trait no `impl` answers is the checker's to say at the call; a duplicate
//! `impl`, an orphan `impl`, and an `impl` that leaves a required method
//! unanswered are nobody's until every module is on the table.

use dux_ast::{Decl, FnDecl, ImplDecl, Program, Type, TypeParam};
use dux_diag::{code, similar_name, Diagnostic};
use dux_source::Span;
use std::collections::HashMap;

/// The methods a trait names, and which of them it answers for itself.
struct Trait {
    /// The module that declared it, written the way a use would write it.
    home: String,
    private: bool,
    /// The trait's own parameters, in order: `By` in `trait Scale<By>`.
    params: Vec<String>,
    methods: Vec<(String, bool)>,
}

impl Trait {
    fn method(&self, name: &str) -> Option<bool> {
        self.methods
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, default)| *default)
    }

    fn asks(&self) -> impl Iterator<Item = &str> {
        self.methods
            .iter()
            .filter(|(_, default)| !default)
            .map(|(name, _)| name.as_str())
    }
}

/// The types a program declares, by the name they are known by, over the
/// built-ins no module owns.
struct Types {
    homes: HashMap<String, String>,
}

const BUILT_INS: &[&str] = &[
    "bool", "byte", "i8", "i16", "i32", "i64", "isize", "u8", "u16", "u32", "u64", "usize", "f32",
    "f64", "int", "uint", "long", "float", "rune", "char", "string", "rawptr",
];

impl Types {
    fn home_of(&self, name: &str) -> Option<&str> {
        self.homes.get(name).map(|home| home.as_str())
    }

    /// Whether a name is a type this build already knows, so no module can be
    /// asked who declared it.
    fn built_in(name: &str) -> bool {
        BUILT_INS.contains(&name)
    }

    /// The type a name written in `home` means: the module's own first, then
    /// the name as written, which is how a type of another module is spelled.
    fn at_home(&self, home: &str, name: &str) -> String {
        let local = format!("{home}{name}");
        if self.homes.contains_key(&local) {
            return local;
        }
        name.to_string()
    }
}

pub fn check(program: &Program) -> Vec<Diagnostic> {
    let scoped = program.scoped();
    let mut traits: HashMap<String, Trait> = HashMap::new();
    let mut types = Types {
        homes: HashMap::new(),
    };
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    // One `impl` of one trait for one type, and the first place it was
    // written. The arguments an `impl` gives its trait join the pair: two
    // `impl`s of one trait for one type are two `impl`s when their arguments
    // differ and one `impl` written twice when they do not.
    let mut pairs: HashMap<(String, String, String), Span> = HashMap::new();

    for entry in scoped.iter() {
        let home = entry.home.as_str();
        match entry.decl {
            Decl::Struct(decl) => {
                types
                    .homes
                    .insert(format!("{home}{}", decl.name.name), home.to_string());
            }
            Decl::Enum(decl) => {
                types
                    .homes
                    .insert(format!("{home}{}", decl.name.name), home.to_string());
            }
            Decl::TypeAlias(decl) => {
                types
                    .homes
                    .insert(format!("{home}{}", decl.name.name), home.to_string());
            }
            Decl::Trait(definition) => {
                let named = format!("{home}{}", definition.name.name);
                if traits.contains_key(&named) {
                    diagnostics.push(
                        Diagnostic::error(
                            code::DUPLICATE_DEFINITION,
                            format!(
                                "the name `{}` is defined more than once",
                                definition.name.name
                            ),
                        )
                        .with_span(definition.name.span)
                        .with_label(format!("`{}` defined again here", definition.name.name))
                        .with_note("a trait is declared once for the whole program"),
                    );
                    continue;
                }
                let mut seen: Vec<&str> = Vec::new();
                for method in &definition.methods {
                    if let Some(again) = seen.iter().find(|known| **known == method.name.name) {
                        diagnostics.push(
                            Diagnostic::error(
                                code::DUPLICATE_DEFINITION,
                                format!("the method `{again}` is named twice by `{named}`"),
                            )
                            .with_label("named again here")
                            .with_help("a trait says each method once")
                            .with_span(method.name.span),
                        );
                        continue;
                    }
                    seen.push(&method.name.name);
                }
                traits.insert(
                    named,
                    Trait {
                        home: home.to_string(),
                        private: definition.private,
                        params: definition
                            .type_params
                            .iter()
                            .filter(|param| !param.is_const)
                            .map(|param| param.name.name.clone())
                            .collect(),
                        methods: definition
                            .methods
                            .iter()
                            .map(|method| (method.name.name.clone(), method.has_body))
                            .collect(),
                    },
                );
            }
            _ => {}
        }
    }

    for entry in scoped.iter() {
        match entry.decl {
            Decl::Trait(definition) => {
                for parameter in &definition.type_params {
                    bounds_reach_traits(&traits, &entry.home, parameter, &mut diagnostics);
                }
            }
            Decl::Fn(function) => {
                for parameter in &function.type_params {
                    bounds_reach_traits(&traits, &entry.home, parameter, &mut diagnostics);
                }
            }
            Decl::Struct(decl) => {
                for parameter in &decl.type_params {
                    bounds_reach_traits(&traits, &entry.home, parameter, &mut diagnostics);
                }
            }
            Decl::Enum(decl) => {
                for parameter in &decl.type_params {
                    bounds_reach_traits(&traits, &entry.home, parameter, &mut diagnostics);
                }
            }
            Decl::Impl(block) => {
                impl_block(
                    &traits,
                    &types,
                    &entry.home,
                    block,
                    &mut pairs,
                    &mut diagnostics,
                );
            }
            _ => {}
        }
    }
    diagnostics
}

/// The name a bound, or an `impl`, written in `home` means: the module's own
/// first, then the name as written — which is where the prelude lives.
fn named_in(traits: &HashMap<String, Trait>, home: &str, name: &str) -> Option<String> {
    let local = format!("{home}{name}");
    if traits.contains_key(&local) {
        return Some(local);
    }
    if traits.contains_key(name) {
        return Some(name.to_string());
    }
    None
}

fn bounds_reach_traits(
    traits: &HashMap<String, Trait>,
    home: &str,
    parameter: &TypeParam,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for bound in &parameter.bounds {
        if named_in(traits, home, &bound.name).is_some() {
            continue;
        }
        diagnostics.push(
            Diagnostic::error(
                code::UNDECLARED,
                format!("cannot find trait `{}` in this scope", bound.name),
            )
            .with_label("not found in this scope")
            .with_help(format!(
                "a bound names a trait: declare `trait {} {{ }}`, or name one the program already has",
                bound.name
            ))
            .with_span(bound.span),
        );
    }
}

fn impl_block(
    traits: &HashMap<String, Trait>,
    types: &Types,
    home: &str,
    block: &ImplDecl,
    pairs: &mut HashMap<(String, String, String), Span>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(trait_name) = block.trait_name.as_ref() else {
        return;
    };
    let Some(named) = named_in(traits, home, &trait_name.name) else {
        diagnostics.push(
            Diagnostic::error(
                code::UNDECLARED,
                format!("cannot find trait `{}` in this scope", trait_name.name),
            )
            .with_label("not found in this scope")
            .with_help(format!(
                "an `impl` implements a trait: declare `trait {} {{ }}` first",
                trait_name.name
            ))
            .with_span(trait_name.span),
        );
        return;
    };
    let definition = &traits[&named];
    if definition.private && definition.home != home && !definition.home.is_empty() {
        diagnostics.push(
            Diagnostic::error(
                code::PRIVATE,
                format!("`{named}` is a `private` trait of another package"),
            )
            .with_note(
                "a trait is implemented elsewhere only while it is not written `private trait`",
            )
            .with_span(trait_name.span),
        );
    }
    // The type the `impl` is about, by the name that reaches it from outside
    // the module it was written in: `Vec3` at home, `shapes.Vec3` from away.
    let owner = types.at_home(home, &block.type_name.name);
    if !block.trait_args.is_empty() && !block.type_params.is_empty() {
        let spelled = spelled_arguments(&block.trait_args);
        diagnostics.push(
            Diagnostic::error(
                code::TRAIT_ARGUMENTS,
                format!(
                    "`impl {named}{spelled} for {}` gives arguments to its trait, and the `impl` is written over its own parameters",
                    block.type_name.name
                ),
            )
            .with_note("a trait's arguments name the types an `impl` answers for, but a generic `impl` has nothing to answer them with yet")
            .with_span(block.span),
        );
        return;
    }
    if block.trait_args.len() != definition.params.len() {
        let spelled = spelled_arguments(&block.trait_args);
        diagnostics.push(
            Diagnostic::error(
                code::TRAIT_ARGUMENTS,
                if definition.params.is_empty() {
                    format!(
                        "`{named}` is written without parameters, but `impl {named}{spelled} for {}` gives it arguments",
                        block.type_name.name
                    )
                } else {
                    format!(
                        "`{named}` names {} {}, but `impl {named}{spelled} for {}` gives {}",
                        definition.params.len(),
                        if definition.params.len() == 1 {
                            "parameter"
                        } else {
                            "parameters"
                        },
                        block.type_name.name,
                        block.trait_args.len(),
                    )
                },
            )
            .with_note(format!(
                "`{named}` is declared `trait {named}<{}>`",
                definition.params.join(", ")
            ))
            .with_span(block.trait_name.as_ref().map(|name| name.span).unwrap_or(block.span)),
        );
        return;
    }
    // One `impl` of a trait for a type, in the whole program. Two impls that
    // differ only in how generic they are are the same pair, and two impls
    // that say the same arguments are the same impl: either is refused where
    // it is written, before either is called.
    let shape = shape_of(&owner, &block.type_args);
    let arguments = arguments_shape(&block.trait_args);
    let written = format!("{named}{}", spelled_arguments(&block.trait_args));
    match pairs.entry((named.clone(), shape, arguments)) {
        std::collections::hash_map::Entry::Occupied(first) => {
            let at = *first.get();
            let mut diagnostic = Diagnostic::error(
                code::DUPLICATE_TRAIT_IMPL,
                format!(
                    "`impl {written} for {}` is written twice",
                    block.type_name.name
                ),
            )
            .with_span(block.span)
            .with_label("this `impl` was already written")
            .with_help("one `impl` of a trait for a type: the program picks one implementation");
            if at != block.span {
                diagnostic = diagnostic.with_related(at, "previous `impl` here");
            }
            diagnostics.push(diagnostic);
            return;
        }
        std::collections::hash_map::Entry::Vacant(slot) => {
            slot.insert(block.span);
        }
    }
    if !stands_where_it_is_written(home, &named, definition, &owner, types) {
        diagnostics.push(
            Diagnostic::error(
                code::ORPHAN_IMPL,
                format!(
                    "this package may not write `impl {named} for {}`",
                    block.type_name.name
                ),
            )
            .with_note(format!(
                "an `impl` is written where the trait or the type is declared: `{named}` is \
                 declared in {}, and `{}` is declared in {}",
                where_declared(&definition.home),
                block.type_name.name,
                where_declared(types.home_of(&owner).unwrap_or(""))
            ))
            .with_span(block.span),
        );
        return;
    }

    let mut written: Vec<&str> = Vec::new();
    for method in &block.methods {
        if !written.iter().any(|known| *known == method.name.name) {
            written.push(&method.name.name);
        } else {
            diagnostics.push(
                Diagnostic::error(
                    code::DUPLICATE_DEFINITION,
                    format!(
                        "`impl {named} for {}` writes `{}` twice",
                        block.type_name.name, method.name.name
                    ),
                )
                .with_label("written again here")
                .with_help("one method of a trait answers for the whole `impl`")
                .with_span(method.name.span),
            );
        }
        match definition.method(&method.name.name) {
            None => {
                let mut diagnostic = Diagnostic::error(
                    code::NOT_A_TRAIT_METHOD,
                    format!("`{}` is not a method of `{named}`", method.name.name),
                )
                .with_label("the trait does not ask for this");
                if let Some(meant) = similar_name(
                    &method.name.name,
                    definition.methods.iter().map(|(name, _)| name.as_str()),
                ) {
                    diagnostic = diagnostic.with_help(format!(
                        "`{named}` has a method that looks like `{}`: `{meant}`",
                        method.name.name
                    ));
                } else {
                    diagnostic = diagnostic.with_note(methods_of(&definition.methods));
                }
                diagnostics.push(diagnostic.with_span(method.name.span));
                continue;
            }
            Some(_) => {
                agrees_with_the_trait(definition, method, &named, block, diagnostics);
            }
        }
    }
    for required in definition.asks() {
        if !written.contains(&required) {
            diagnostics.push(
                Diagnostic::error(
                    code::MISSING_TRAIT_METHOD,
                    format!(
                        "not all trait items implemented: `{required}` is missing from `impl {named} for {}`",
                        block.type_name.name
                    ),
                )
                .with_label(format!("missing `{required}` in this `impl`"))
                .with_help(format!("write `fn {required}` in the `impl`"))
                .with_span(block.span),
            );
        }
    }
}

/// One `impl` of a trait for a type, in the whole program. The pair is what
/// coherence keeps unique; two impls that differ only in how generic they are
/// are the same pair, and the second is refused where it is written.
fn stands_where_it_is_written(
    home: &str,
    named: &str,
    definition: &Trait,
    owner: &str,
    types: &Types,
) -> bool {
    let _ = named;
    if definition.home == home {
        return true;
    }
    if let Some(at) = types.home_of(owner) {
        // A type this program declares belongs to the module that wrote it.
        // One it does not — a C record named through its namespace — is at
        // home wherever it was imported, and nothing here says which module
        // reached for it.
        return at == home || at.is_empty();
    }
    Types::built_in(owner) || owner.contains('.') || definition.home.is_empty()
}

fn agrees_with_the_trait(
    definition: &Trait,
    method: &FnDecl,
    named: &str,
    block: &ImplDecl,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let _ = definition;
    let mut says = |why: String, span: Span| {
        diagnostics.push(
            Diagnostic::error(
                code::MISSING_TRAIT_METHOD,
                format!(
                    "`{}` of `impl {named} for {}` does not answer the trait: {why}",
                    method.name.name, block.type_name.name
                ),
            )
            .with_label("the `impl` must answer the trait exactly as it was written")
            .with_note(format!(
                "`{named}` says what `{}` means for every type that stands behind it",
                method.name.name
            ))
            .with_span(span),
        );
    };
    if !method.has_body {
        says(
            "an `impl` says what the method does".to_string(),
            method.name.span,
        );
    }
    if !method.type_params.is_empty() {
        says(
            "a method of an `impl` is not written over its own parameters".to_string(),
            method.name.span,
        );
    }
}

fn methods_of(methods: &[(String, bool)]) -> String {
    let names = methods
        .iter()
        .map(|(name, _)| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("`{names}` are the methods it names")
}

/// The type an `impl` is about, said with whatever its arguments are written
/// as: `Pair<T>` and `Pair<i32>` are one shape, because one `impl` covers them.
fn shape_of(owner: &str, args: &[dux_ast::Type]) -> String {
    if args.is_empty() {
        return owner.to_string();
    }
    format!(
        "{owner}<{}>",
        args.iter().map(|_| "_").collect::<Vec<_>>().join(", ")
    )
}

/// The arguments an `impl` gives its trait, spelled as they were written:
/// two `impl`s answer one trait for one type through different arguments,
/// and the same arguments twice is one `impl` written twice.
fn arguments_shape(args: &[Type]) -> String {
    args.iter()
        .map(Type::spelled)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The arguments a trait was written with, said the way the program wrote
/// them: `<f32>` for one, `<f32, Vec3>` for two, nothing for none.
fn spelled_arguments(args: &[Type]) -> String {
    if args.is_empty() {
        return String::new();
    }
    format!("<{}>", arguments_shape(args))
}

/// Where a declaration was written, said the way a reader would name it.
fn where_declared(home: &str) -> String {
    if home.is_empty() {
        return "the prelude or this file".to_string();
    }
    format!("`{}`", home.trim_end_matches('.'))
}
