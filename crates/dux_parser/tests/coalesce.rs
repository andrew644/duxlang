//! What `a ?? b` stands for: what `a` holds, or what was written to stand in
//! when it holds nothing. The doubled mark sits below every other operator, so
//! each side is read as a whole expression.

use dux_source::SourceMap;

fn lexed(source: &str) -> dux_lexer::Lexed {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    dux_lexer::lex(&sources, file)
}

fn parsed(source: &str) -> dux_ast::Program {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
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

#[test]
fn the_doubled_mark_lands_between_what_may_hold_and_what_stands_in() {
    let dumped = dux_ast::dump::dump(&parsed("fn f() {\n    got := found() ?? 0\n}\n"));
    assert!(dumped.contains("found() ?? 0"), "{dumped}");
}

#[test]
fn a_row_of_doubled_marks_groups_from_the_left() {
    let dumped = dux_ast::dump::dump(&parsed(
        "fn f() {\n    got := one() ?? two() ?? three()\n}\n",
    ));
    assert!(
        dumped.contains("(one() ?? two()) ?? three()")
            || dumped.contains("one() ?? two() ?? three()"),
        "{dumped}"
    );
}

#[test]
fn each_side_of_a_doubled_mark_is_read_as_a_whole_expression() {
    let dumped = dux_ast::dump::dump(&parsed(
        "fn f() {\n    got := found() ?? low() + high()\n}\n",
    ));
    assert!(
        dumped.contains("found() ?? (low() + high())"),
        "the right side should take the sum: {dumped}"
    );
    let dumped = dux_ast::dump::dump(&parsed(
        "fn f() {
    got := low() + high() ?? found()
}
",
    ));
    assert!(
        dumped.contains("(low() + high()) ?? found()"),
        "the left side should take the sum: {dumped}"
    );
}

#[test]
fn a_range_end_takes_what_stands_in() {
    let dumped = dux_ast::dump::dump(&parsed(
        "fn f() {
    walk(0..high() ?? 1)
}
",
    ));
    assert!(
        dumped.contains("0..(high() ?? 1)") || dumped.contains("0..high() ?? 1"),
        "{dumped}"
    );
}

#[test]
fn a_line_break_ends_a_row_of_doubled_marks() {
    let dumped = dux_ast::dump::dump(&parsed(
        "fn f() {\n    got := found() ?? 0\n    print(got)\n}\n",
    ));
    assert!(dumped.contains("found() ?? 0"), "{dumped}");
    assert!(dumped.contains("print(got)"), "{dumped}");
}

#[test]
fn a_doubled_mark_that_leaves_what_it_stands_for_out_is_refused() {
    let messages = {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "fn f() {\n    got := found() ??\n}\n");
        let lexed = dux_lexer::lex(&sources, file);
        dux_parser::parse(&sources, &lexed.tokens)
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.clone())
            .collect::<Vec<_>>()
    };
    assert!(
        messages
            .iter()
            .any(|m| m.contains("expected what to stand in after `??`")),
        "{messages:?}"
    );
}

#[test]
fn the_doubled_mark_survives_a_format_round_trip() {
    let source = "fn f() {\n    got := found() ?? 0\n    deep := one() ?? two() ?? three()\n}\n";
    let once = shaped(source);
    let again = shaped(&once);
    assert_eq!(again, once, "{once}");
    assert!(once.contains("found() ?? 0"), "{once}");
    assert!(once.contains("one() ?? two() ?? three()"), "{once}");
}
