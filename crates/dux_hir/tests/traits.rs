//! The whole-program trait rules: coherence, the orphan rule, and an `impl`
//! answering what its trait asks.

use dux_diag::Diagnostic;
use dux_hir::{check, resolve};
use dux_source::SourceMap;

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
    diagnose(source)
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
fn a_module_that_owns_neither_the_trait_nor_the_type_may_not_write_the_impl() {
    let source = "mod kinds {
    pub trait Show {
        fn show(self) -> string
    }
}

mod shapes {
    pub struct Shape {
        sides: i32,
    }
}

impl kinds.Show for shapes.Shape {
    fn show(self) -> string {
        return \"shape\"
    }
}
";
    let found = diagnose(source);
    assert!(
        found.iter().any(|d| d.code == "E0306"
            && d.message
                .contains("may not write `impl kinds.Show for shapes.Shape`")),
        "{found:?}"
    );
}

#[test]
fn the_module_that_declares_the_type_may_implement_a_foreign_trait() {
    let source = "mod kinds {
    pub trait Show {
        fn show(self) -> string
    }
}

mod shapes {
    pub struct Shape {
        sides: i32,
    }

    impl kinds.Show for Shape {
        fn show(self) -> string {
            return \"shape\"
        }
    }
}
";
    let found = diagnose(source);
    assert!(
        !found.iter().any(|d| d.code == "E0306"),
        "the type's own module is where an impl belongs: {found:?}"
    );
}

#[test]
fn a_trait_the_program_ships_may_be_implemented_from_anywhere() {
    let source = "mod shapes {
    pub struct Shape {
        sides: i32,
    }

    impl Show for Shape {
        fn show(self) -> string {
            return \"shape\"
        }
    }
}

trait Show {
    fn show(self) -> string
}
";
    let found = diagnose(source);
    assert!(
        !found.iter().any(|d| d.code == "E0306"),
        "a trait the whole program is read on top of belongs to every module: {found:?}"
    );
}

#[test]
fn a_primitive_belongs_to_no_module() {
    let source = "mod numbers {
    impl Ord for i32 {
        fn less(self, other: i32) -> bool {
            return self < other
        }
    }
}

trait Ord {
    fn less(self, other: i32) -> bool
}
";
    let found = diagnose(source);
    assert!(
        !found.iter().any(|d| d.code == "E0306"),
        "no module owns `i32`, so any module may teach it: {found:?}"
    );
}

#[test]
fn a_private_trait_is_not_implemented_elsewhere() {
    let source = "mod kinds {
    trait Show {
        fn show(self) -> string
    }
}

struct Point {
    x: i32,
}

impl kinds.Show for Point {
    fn show(self) -> string {
        return \"point\"
    }
}
";
    let found = diagnose(source);
    assert!(
        found.iter().any(|d| d.code == "E0113"),
        "a trait another module keeps is not the program's to implement: {found:?}"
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
