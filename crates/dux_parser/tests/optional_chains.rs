//! A chain written `found().?name` walks the rest of its tail only when what
//! stands before `.?` holds something. The parser keeps the tail as it was
//! written, so the formatter can put it back the same way.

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

fn complained(source: &str) -> Vec<String> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
    dux_parser::parse(&sources, &lexed.tokens)
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect()
}

fn shaped(source: &str) -> String {
    let program = parsed(source);
    dux_ast::fmt::format(&program, &lexed(source).comments, source).text
}

#[test]
fn a_chain_keeps_the_field_it_reached_for() {
    let dumped = dux_ast::dump::dump(&parsed("fn f() {\n    got := find().?name\n}\n"));
    assert!(dumped.contains("find().?name"), "{dumped}");
}

#[test]
fn a_chain_keeps_every_step_written_after_the_mark() {
    let dumped = dux_ast::dump::dump(&parsed("fn f() {\n    got := find().?deep.total\n}\n"));
    assert!(dumped.contains("find().?deep.total"), "{dumped}");
}

#[test]
fn a_chain_may_reach_for_a_call() {
    let dumped = dux_ast::dump::dump(&parsed("fn f() {\n    got := find().?doubled(2)\n}\n"));
    assert!(dumped.contains("find().?doubled(2)"), "{dumped}");
}

#[test]
fn a_chain_may_reach_for_an_index() {
    let dumped = dux_ast::dump::dump(&parsed("fn f() {\n    got := find().?tags[2]\n}\n"));
    assert!(dumped.contains("find().?tags[2]"), "{dumped}");
}

#[test]
fn a_chain_may_reach_for_a_numbered_member() {
    let dumped = dux_ast::dump::dump(&parsed("fn f() {\n    got := find().?1\n}\n"));
    assert!(dumped.contains("find().?1"), "{dumped}");
}

#[test]
fn a_chain_written_across_two_options_keeps_both_marks() {
    let dumped = dux_ast::dump::dump(&parsed("fn f() {\n    got := found().?deep.?total\n}\n"));
    assert!(dumped.contains("found().?deep.?total"), "{dumped}");
}

#[test]
fn the_formatter_writes_a_chain_as_it_was_written() {
    for source in [
        "fn f() {\n    got := find().?name\n}\n",
        "fn f() {\n    got := find().?deep.total\n}\n",
        "fn f() {\n    got := find().?doubled(2)\n}\n",
        "fn f() {\n    got := find().?tags[2]\n}\n",
        "fn f() {\n    got := found().?deep.?total\n}\n",
        "fn f() {\n    got := find().?1\n}\n",
    ] {
        assert_eq!(shaped(source), source);
    }
}

#[test]
fn a_mark_with_nothing_after_it_is_refused() {
    let found = complained("fn f() {\n    got := find().?\n}\n");
    assert!(
        found.iter().any(|m| m.contains("reaches for nothing")),
        "{found:?}"
    );
}

#[test]
fn a_mark_reaches_no_further_than_the_line_it_was_written_on() {
    let found = complained("fn f() {\n    got := find().?\n    other := 1\n}\n");
    assert!(
        found.iter().any(|m| m.contains("reaches for nothing")),
        "{found:?}"
    );
}
