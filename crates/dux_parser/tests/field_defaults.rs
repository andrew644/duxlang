//! A `struct` field may carry a default: `size: i32 = 8`. The formatter keeps
//! it. A variant's named fields write no defaults.

use dux_ast::{Decl, Program, StructDecl, VariantBody};
use dux_source::SourceMap;

fn lexed(source: &str) -> dux_lexer::Lexed {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    dux_lexer::lex(&sources, file)
}

fn parse(source: &str) -> Program {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
    assert!(
        lexed.diagnostics.is_empty(),
        "fixture must lex: {:?}",
        lexed.diagnostics
    );
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed
            .diagnostics
            .iter()
            .all(|d| d.code == dux_diag::code::UNSUPPORTED_IN_BUILD),
        "fixture must parse: {:?}",
        parsed.diagnostics
    );
    parsed.program
}

fn shaped(source: &str) -> String {
    let program = parse(source);
    dux_ast::fmt::format(&program, &lexed(source).comments, source).text
}

fn counter(source: &str) -> StructDecl {
    for decl in &parse(source).decls {
        if let Decl::Struct(record) = decl {
            return record.clone();
        }
    }
    panic!("no struct in the fixture")
}

#[test]
fn a_field_keeps_the_default_it_was_written_with() {
    let record = counter("struct Size { size: i32 = 8 }\n");
    assert!(record.fields[0].default.is_some(), "the default was kept");
}

#[test]
fn a_field_written_without_one_carries_nothing() {
    let record = counter("struct Size { size: i32 }\n");
    assert!(record.fields[0].default.is_none());
}

#[test]
fn the_formatter_writes_a_field_default_back() {
    let once = shaped("struct Size { size: i32 = 8 }\n");
    assert!(once.contains("size: i32 = 8,"), "{once}");
    assert_eq!(once, shaped(once.trim()));
}

#[test]
fn a_variant_field_that_writes_a_default_is_refused() {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", "enum E { A { x: i32 = 1 } }\n");
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed.diagnostics.iter().any(|d| d
            .message
            .contains("a variant carries what a value hands it")),
        "{:?}",
        parsed.diagnostics
    );
}

#[test]
fn a_variant_named_body_still_parses_without_defaults() {
    for decl in &parse("enum E { A { x: i32 } }\n").decls {
        if let Decl::Enum(sum) = decl {
            let VariantBody::Named(fields) = &sum.variants[0].body else {
                panic!("a named body");
            };
            assert!(fields[0].default.is_none());
            return;
        }
    }
    panic!("no enum");
}
