//! The whole-program trait rules: coherence, the orphan rule, and an `impl`
//! answering what its trait asks.

use dux_ast::{Decl, Ident, NamespaceDecl, Program};
use dux_diag::Diagnostic;
use dux_hir::{check, resolve};
use dux_source::{FileId, SourceMap, Span};

/// The shape the driver gathers a program into: each piece is one package's
/// declarations, and the piece named `""` is the entry package.
fn gathered(pieces: &[(&str, &str)]) -> Program {
    let mut program = Program::default();
    for (name, text) in pieces {
        let parsed = dux_parser::parse_text("t.dux", text);
        assert!(
            parsed.diagnostics.is_empty(),
            "fixture must parse: {:?}",
            parsed.diagnostics
        );
        if name.is_empty() {
            program.decls.extend(parsed.program.decls);
            continue;
        }
        program.decls.push(Decl::Namespace(NamespaceDecl {
            attributes: Vec::new(),
            private: false,
            name: Ident {
                name: name.to_string(),
                span: Span::new(FileId(0), 0, 0),
            },
            decls: parsed.program.decls,
            span: Span::new(FileId(0), 0, 0),
        }));
    }
    program
}

fn ask(pieces: &[(&str, &str)]) -> Vec<Diagnostic> {
    let mut program = gathered(pieces);
    let mut diagnostics = resolve(&program).diagnostics;
    diagnostics.extend(check(&mut program));
    diagnostics
}

const SHOW_TRAIT: &str = "trait Show {
    fn show(self) -> string
}
";

const SHAPE: &str = "struct Shape {
    sides: i32,
}
";

const IMPL_AWAY: &str = "fn main() {
    return
}

impl kinds.Show for shapes.Shape {
    fn show(self) -> string {
        return \"shape\"
    }
}
";

const SHOW: &str = "trait Show {
    fn show(self) -> string
}

struct Point {
    x: i32,
}
";

fn completed(source: &str) -> String {
    match source.contains("fn main") {
        true => source.to_string(),
        false => format!("{source}\nfn main() {{ return }}\n"),
    }
}

fn diagnose(source: &str) -> Vec<Diagnostic> {
    ask(&[("", source)])
}

fn diagnosed(source: &str) -> Vec<Diagnostic> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", completed(source));
    let lexed = dux_lexer::lex(&sources, file);
    let mut parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed.diagnostics.is_empty(),
        "fixture must parse: {:?}",
        parsed.diagnostics
    );
    let mut diagnostics = resolve(&parsed.program).diagnostics;
    diagnostics.extend(check(&mut parsed.program));
    diagnostics
}

fn codes(source: &str) -> Vec<&'static str> {
    diagnosed(source)
        .iter()
        .filter(|diagnostic| {
            diagnostic.message.contains("impl")
                || diagnostic.message.contains("trait")
                || diagnostic.message.contains("bound")
        })
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn an_impl_that_answers_its_trait_is_silent() {
    let source = format!(
        "{SHOW}\nimpl Show for Point {{\n    fn show(self) -> string {{\n        return \"point\"\n    }}\n}}\n"
    );
    assert_eq!(codes(&source), Vec::<&str>::new());
}

#[test]
fn an_impl_missing_a_required_method_is_refused() {
    let source = format!("{SHOW}\nimpl Show for Point {{\n}}\n");
    let found = diagnose(&source);
    assert!(
        found.iter().any(|d| d.code == "E0301"
            && d.message
                .contains("`show` is missing from `impl Show for Point`")
            && d.message.contains("impl Show for Point")),
        "{found:?}"
    );
}

#[test]
fn a_trait_method_written_with_a_blank_body_is_a_default_the_impl_never_owes() {
    let source = "trait Loud {
    fn shout(self) { }
}

struct Bell {
}

impl Loud for Bell {
}
";
    assert_eq!(codes(source), Vec::<&str>::new());
}

#[test]
fn an_impl_writing_a_method_its_trait_does_not_name_is_refused() {
    let source = format!(
        "{SHOW}\nimpl Show for Point {{\n    fn show(self) -> string {{\n        return \"point\"\n    }}\n\n    fn wiggle(self) {{\n        return\n    }}\n}}\n"
    );
    let found = diagnose(&source);
    assert!(
        found
            .iter()
            .any(|d| d.code == "E0305" && d.message == "`wiggle` is not a method of `Show`"),
        "{found:?}"
    );
}

#[test]
fn one_impl_of_a_trait_for_a_type_in_the_whole_program() {
    let source = format!(
        "{SHOW}\nimpl Show for Point {{\n    fn show(self) -> string {{\n        return \"one\"\n    }}\n}}\n\nimpl Show for Point {{\n    fn show(self) -> string {{\n        return \"two\"\n    }}\n}}\n"
    );
    let found = diagnose(&source);
    assert!(
        found
            .iter()
            .any(|d| d.code == "E0302" && d.message.contains("is written twice")),
        "{found:?}"
    );
}

#[test]
fn a_generic_impl_and_a_concrete_one_are_the_same_pair() {
    let source = "trait Show {
    fn show(self) -> string
}

struct Pair<A> {
    first: A,
}

impl<A> Show for Pair<A> {
    fn show(self) -> string {
        return \"pair\"
    }
}

impl Show for Pair<i32> {
    fn show(self) -> string {
        return \"ints\"
    }
}
";
    let found = diagnose(source);
    assert!(
        found.iter().any(|d| d.code == "E0302"),
        "two impls that could both answer one call are refused: {found:?}"
    );
}

#[test]
fn a_bound_naming_no_trait_is_refused() {
    let source = "fn report<T: Shown>(x: T) {\n}\n";
    let found = diagnose(source);
    assert!(
        found
            .iter()
            .any(|d| d.code == "E0110" && d.message == "cannot find trait `Shown` in this scope"),
        "{found:?}"
    );
}

#[test]
fn an_impl_of_no_trait_any_is_refused() {
    let source = format!("{SHOW}\nimpl Shown for Point {{\n    fn show(self) -> string {{\n        return \"p\"\n    }}\n}}\n");
    let found = diagnose(&source);
    assert!(
        found
            .iter()
            .any(|d| d.code == "E0110" && d.message == "cannot find trait `Shown` in this scope"),
        "{found:?}"
    );
}

#[test]
fn a_trait_written_twice_is_refused() {
    let source = format!("{SHOW}\ntrait Show {{\n    fn other(self)\n}}\n");
    let found = diagnose(&source);
    assert!(found.iter().any(|d| d.code == "E0111"), "{found:?}");
}

#[test]
fn a_package_that_owns_neither_the_trait_nor_the_type_may_not_write_the_impl() {
    let found = ask(&[("kinds", SHOW_TRAIT), ("shapes", SHAPE), ("", IMPL_AWAY)]);
    assert!(
        found.iter().any(|d| d.code == "E0306"
            && d.message
                .contains("may not write `impl kinds.Show for shapes.Shape`")),
        "{found:?}"
    );
}

#[test]
fn the_package_that_declares_the_type_may_implement_a_foreign_trait() {
    let found = ask(&[
        ("kinds", SHOW_TRAIT),
        (
            "shapes",
            "struct Shape {\n    sides: i32,\n}\n\nimpl kinds.Show for Shape {\n    fn show(self) -> string {\n        return \"shape\"\n    }\n}\n",
        ),
        ("", "fn main() {\n    return\n}"),
    ]);
    assert!(
        !found.iter().any(|d| d.code == "E0306"),
        "the type's own package is where an impl belongs: {found:?}"
    );
}

#[test]
fn a_trait_the_program_ships_may_be_implemented_from_anywhere() {
    let found = ask(&[
        (
            "shapes",
            "struct Shape {\n    sides: i32,\n}\n\nimpl Show for Shape {\n    fn show(self) -> string {\n        return \"shape\"\n    }\n}\n",
        ),
        (
            "",
            "trait Show {\n    fn show(self) -> string\n}\n\nfn main() {\n    return\n}",
        ),
    ]);
    assert!(
        !found.iter().any(|d| d.code == "E0306"),
        "a trait the whole program is read on top of belongs to every package: {found:?}"
    );
}

#[test]
fn a_primitive_belongs_to_no_package() {
    let found = ask(&[
        (
            "numbers",
            "impl Ord for i32 {\n    fn less(self, other: i32) -> bool {\n        return self < other\n    }\n}\n",
        ),
        ("", "trait Ord {\n    fn less(self, other: i32) -> bool\n}\n\nfn main() {\n    return\n}"),
    ]);
    assert!(
        !found.iter().any(|d| d.code == "E0306"),
        "no package owns `i32`, so any package may teach it: {found:?}"
    );
}

#[test]
fn a_private_trait_is_not_implemented_elsewhere() {
    let found = ask(&[
        ("kinds", "private trait Show {\n    fn show(self) -> string\n}\n"),
        (
            "",
            "struct Point {\n    x: i32,\n}\n\nimpl kinds.Show for Point {\n    fn show(self) -> string {\n        return \"point\"\n    }\n}\n\nfn main() {\n    return\n}",
        ),
    ]);
    assert!(
        found.iter().any(|d| d.code == "E0113"),
        "a trait another package keeps is not the program's to implement: {found:?}"
    );
}

#[test]
fn an_impl_leaving_a_default_method_alone_is_silent() {
    let source = "trait Show {
    fn show(self) -> string
    fn show_line(self) {
        println(self.show())
    }
}

struct Point {
    x: i32,
}

impl Show for Point {
    fn show(self) -> string {
        return \"point\"
    }
}
";
    assert_eq!(codes(source), Vec::<&str>::new());
}
