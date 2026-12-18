use dux_ast::{Decl, Ident, NamespaceDecl, Program};
use dux_diag::Diagnostic;
use dux_hir::{check, resolve};
use dux_source::{FileId, Span};

/// A program in pieces: each piece is one package's declarations, and the
/// piece named `""` is the entry package the program is read from. This is
/// the shape the driver gathers before the HIR is asked anything; a test
/// below the driver says it by hand.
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

const MATH: &str = "fn square(x: i32) -> i32 {
    return twice(x)
}

fn twice(x: i32) -> i32 {
    return x * 2
}
";

fn completed(source: &str) -> String {
    match source.contains("fn main") {
        true => source.to_string(),
        false => format!("{source}\nfn main() {{ return }}\n"),
    }
}

fn reported(pieces: &[(&str, &str)]) -> Vec<Diagnostic> {
    let mut program = gathered(pieces);
    let mut diagnostics = resolve(&program).diagnostics;
    diagnostics.extend(check(&mut program));
    diagnostics
}

fn codes(pieces: &[(&str, &str)]) -> Vec<&'static str> {
    reported(pieces).iter().map(|d| d.code).collect()
}

#[test]
fn a_declaration_is_known_by_where_its_package_says() {
    let pieces = [
        ("math", MATH),
        ("", "fn main() {\n    println($\"{}\", math.square(3))\n}"),
    ];
    assert_eq!(
        codes(&pieces),
        Vec::<&str>::new(),
        "one call through the package it lives in: {:?}",
        reported(&pieces)
    );
}

#[test]
fn a_package_reads_its_own_names_bare() {
    let pieces = [
        ("math", MATH),
        ("", "fn main() {\n    println($\"{}\", twice(3))\n}"),
    ];
    let reported = reported(&pieces);
    assert_eq!(codes(&pieces), vec![dux_diag::code::UNDECLARED]);
    assert!(
        reported[0].message.contains("twice"),
        "the name that was not found is the name that was written: {:?}",
        reported[0]
    );
}

#[test]
fn two_packages_may_say_the_same_name() {
    let pieces = [
        ("a", "fn helper() -> i32 {\n    return 1\n}"),
        ("b", "fn helper() -> i32 {\n    return 2\n}"),
        (
            "",
            "fn main() {\n    println($\"{}\", a.helper() + b.helper())\n}",
        ),
    ];
    assert_eq!(
        codes(&pieces),
        Vec::<&str>::new(),
        "two `helper`s, two places: {:?}",
        reported(&pieces)
    );
}

#[test]
fn a_record_in_a_package_is_written_bare_inside_and_qualified_outside() {
    let shape =
        "struct Size {\n    w: i32,\n}\n\nfn area(s: Size) -> i32 {\n    return s.w * s.w\n}\n";
    let pieces = [
        ("shape", shape),
        (
            "",
            "fn main() {\n    s := shape.Size { w: 3 }\n    println($\"{}\", shape.area(s))\n}",
        ),
    ];
    assert_eq!(
        codes(&pieces),
        Vec::<&str>::new(),
        "{:?}",
        reported(&pieces)
    );

    let wrong = [
        ("shape", shape),
        (
            "",
            "fn main() {\n    println($\"{}\", shape.area(shape.Size { w: \"three\" }))\n}",
        ),
    ];
    assert_eq!(
        codes(&wrong),
        vec![dux_diag::code::TYPE_MISMATCH],
        "the record outside is the same record the package's own code reads: {:?}",
        reported(&wrong)
    );
}

#[test]
fn a_generic_function_lives_where_it_was_written() {
    let picks = "fn bigger<T>(a: T, b: T) -> T {\n    return if a > b { a } else { b }\n}\n";
    let pieces = [
        ("picks", picks),
        (
            "",
            "fn main() {\n    println($\"{}\", picks.bigger(3, 9))\n}",
        ),
    ];
    assert_eq!(
        codes(&pieces),
        Vec::<&str>::new(),
        "{:?}",
        reported(&pieces)
    );

    let wrong = [
        ("picks", picks),
        (
            "",
            "fn main() {\n    println($\"{}\", picks.bigger(3, \"nine\"))\n}",
        ),
    ];
    assert!(
        !codes(&wrong).is_empty(),
        "the arguments of one instantiation still have to agree"
    );
}

#[test]
fn a_package_that_said_nothing_is_still_gathered() {
    let pieces = [
        ("quiet", ""),
        ("", "fn main() {\n    println($\"{}\", 1)\n}"),
    ];
    assert_eq!(
        codes(&pieces),
        Vec::<&str>::new(),
        "{:?}",
        reported(&pieces)
    );
}
