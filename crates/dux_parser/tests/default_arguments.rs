//! A parameter written `times: i64 = 1` carries what it stands for when the
//! call leaves the argument out. The formatter keeps what was written.

use dux_ast::{Decl, FnDecl, Program, Stmt};
use dux_source::SourceMap;

fn lexed(source: &str) -> dux_lexer::Lexed {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    dux_lexer::lex(&sources, file)
}

fn parsed(source: &str) -> Program {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
    assert!(
        lexed.diagnostics.is_empty(),
        "fixture must lex cleanly: {:?}",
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
    let program = parsed(source);
    dux_ast::fmt::format(&program, &lexed(source).comments, source).text
}

/// The first `fn` the program writes.
fn first(source: &str) -> FnDecl {
    for declaration in &parsed(source).decls {
        if let Decl::Fn(function) = declaration {
            return function.clone();
        }
    }
    panic!("no function in the fixture")
}

#[test]
fn a_parameter_keeps_what_it_was_written_with() {
    let written = first("fn log(quiet: bool = false) {\n    print(\"x\\n\")\n}\n");
    let times = &written.params[0];
    assert!(times.default.is_some(), "the default was kept");
}

#[test]
fn a_parameter_written_without_one_carries_nothing() {
    let written = first("fn log(message: string) {\n    print(\"x\\n\")\n}\n");
    assert!(written.params[0].default.is_none());
}

#[test]
fn each_parameter_keeps_its_own_default() {
    let written = first(
        "fn log(message: string, times: i64 = 1, loud: bool = false) {\n    print(\"x\\n\")\n}\n",
    );
    assert!(written.params[0].default.is_none());
    assert!(written.params[1].default.is_some());
    assert!(written.params[2].default.is_some());
}

#[test]
fn a_default_holds_a_call_or_a_record_or_a_variant() {
    let written = first(
        "fn laid_out(inner: Box = default_box(), edge: Edge = Edge { x: 1 }, seen: Option<i64> = None) {\n    print(\"x\\n\")\n}",
    );
    for param in &written.params {
        assert!(
            param.default.is_some(),
            "{} lost its default",
            param.name.name
        );
    }
}

#[test]
fn the_formatter_writes_the_default_after_the_type() {
    let shaped = shaped("fn log(message: string, times: i64=1) {\n    print(\"x\\n\")\n}\n");
    assert_eq!(
        shaped,
        "fn log(message: string, times: i64 = 1) {\n    print(\"x\\n\")\n}\n"
    );
}

#[test]
fn the_formatter_leaves_a_parameter_written_without_one_alone() {
    let shaped = shaped("fn log(message: string) {\n    print(\"x\\n\")\n}\n");
    assert_eq!(
        shaped,
        "fn log(message: string) {\n    print(\"x\\n\")\n}\n"
    );
}

#[test]
fn a_function_written_with_defaults_is_written_the_same_twice() {
    let source = "fn log(message: string, times: i64 = 1, loud: bool = false) -> i64 {\n    return times\n}\n\nfn main() {\n    log(\"hi\")\n    log(\"hi\", 2)\n    log(\"hi\", 2, true)\n}\n";
    let once = shaped(source);
    assert_eq!(once, source);
    assert_eq!(shaped(&once), once);
}

#[test]
fn the_dump_shows_what_a_parameter_stands_for() {
    let dumped = dux_ast::dump::dump(&parsed(
        "fn log(message: string, times: i64 = 1) {\n    print(\"x\\n\")\n}\n",
    ));
    assert!(dumped.contains("message: string"), "{dumped}");
    assert!(dumped.contains("times: i64 = 1"), "{dumped}");
}

#[test]
fn a_default_is_not_taken_for_the_body() {
    let program = parsed("fn main() {\n    count := 1;\n    count = 2;\n}\n");
    let statements = match &program.decls[0] {
        Decl::Fn(function) => function.body.stmts.clone(),
        _ => panic!("expected a function"),
    };
    assert_eq!(statements.len(), 2);
    assert!(matches!(statements[1], Stmt::Assign { .. }));
}
