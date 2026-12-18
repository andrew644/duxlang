//! How a text is written between quotes, and what the formatter gives back.

use dux_ast::{Decl, Expr, InterpolationPart, Program, Stmt, StrKind};
use dux_diag::Diagnostic;
use dux_source::SourceMap;

fn lexed(source: &str) -> (dux_source::SourceMap, dux_lexer::Lexed) {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
    (sources, lexed)
}

fn parsed(source: &str) -> Program {
    let (sources, lexed) = lexed(source);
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

/// What the program is told about a text it wrote, from the first lexing and
/// the first parse.
fn told(source: &str) -> Vec<String> {
    let (sources, lexed) = lexed(source);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    lexed
        .diagnostics
        .iter()
        .chain(parsed.diagnostics.iter())
        .map(|one: &Diagnostic| one.message.clone())
        .collect()
}

fn shaped(source: &str) -> String {
    let (_, lexed) = lexed(source);
    let parsed = parsed(source);
    dux_ast::fmt::format(&parsed, &lexed.comments, source).text
}

/// The first argument of the first call the program makes.
fn first_argument(program: &Program) -> &Expr {
    for declaration in &program.decls {
        let Decl::Fn(function) = declaration else {
            continue;
        };
        for statement in &function.body.stmts {
            if let Stmt::Expr {
                expr: Expr::Call { args, .. },
                ..
            } = statement
            {
                if let Some(first) = args.first() {
                    return first;
                }
            }
        }
    }
    panic!("no call in the fixture")
}

const ONE_LINE: &str = "fn main() {\n    print(\"one\")\n}\n";
const OVER_LINES: &str = "fn main() {\n    print(r#\"one\ntwo\"#)\n}\n";
const MARKS_WRITTEN: &str = "fn main() {\n    print(r##\"a \"# b\"##)\n}\n";
const HOLES_OVER_LINES: &str = "fn main() {\n    print($#\"one\ntwo {n}\"#)\n}\n";
const QUOTE_IN_A_HOLE: &str = "fn main() {\n    print($#\"said {said(\"hi\")}\"#)\n}\n";
const ONE_MARK_HOLE: &str = "fn main() {\n    print($\"one {n}\")\n}\n";

#[test]
fn marks_write_a_text_that_runs_over_lines() {
    assert!(
        matches!(first_argument(&parsed(OVER_LINES)), Expr::Str { text, kind, .. }
            if text == "one\ntwo" && matches!(kind, StrKind::Raw(1))),
        "{:?}",
        first_argument(&parsed(OVER_LINES))
    );
}

#[test]
fn the_marks_written_between_the_prefix_and_the_quotes_are_kept() {
    assert!(
        matches!(first_argument(&parsed(MARKS_WRITTEN)), Expr::Str { text, kind, .. }
            if text == "a \"# b" && matches!(kind, StrKind::Raw(2))),
        "{:?}",
        first_argument(&parsed(MARKS_WRITTEN))
    );
}

#[test]
fn a_text_that_wears_no_marks_still_holds_the_escapes() {
    assert!(
        matches!(first_argument(&parsed(ONE_LINE)), Expr::Str { text, kind, .. }
            if text == "one" && *kind == StrKind::Utf8),
        "{:?}",
        first_argument(&parsed(ONE_LINE))
    );
}

#[test]
fn the_formatter_gives_back_the_lines_and_the_marks() {
    for written in [
        ONE_LINE,
        OVER_LINES,
        MARKS_WRITTEN,
        HOLES_OVER_LINES,
        QUOTE_IN_A_HOLE,
        ONE_MARK_HOLE,
    ] {
        assert_eq!(shaped(written), written, "written: {written}");
    }
}

#[test]
fn an_interpolation_between_marks_keeps_its_marks() {
    match first_argument(&parsed(HOLES_OVER_LINES)) {
        Expr::InterpString { parts, marks, .. } => {
            assert_eq!(*marks, 1, "the marks the program wrote are kept");
            assert!(
                matches!(&parts[0], InterpolationPart::Text(text) if text == "one\ntwo "),
                "{:?}",
                parts[0]
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_hole_may_hold_a_quote_when_the_text_wears_marks() {
    match first_argument(&parsed(QUOTE_IN_A_HOLE)) {
        Expr::InterpString { parts, marks, .. } => {
            assert_eq!(*marks, 1);
            assert_eq!(parts.len(), 2, "text, then the hole that closes it");
            assert!(
                matches!(
                    &parts[1],
                    InterpolationPart::Hole {
                        written: Some(_),
                        ..
                    }
                ),
                "{:?}",
                parts[1]
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn one_quote_at_each_end_still_writes_one_line() {
    assert!(
        matches!(
            first_argument(&parsed(ONE_MARK_HOLE)),
            Expr::InterpString { marks: 0, .. }
        ),
        "{:?}",
        first_argument(&parsed(ONE_MARK_HOLE))
    );
}

#[test]
fn an_interpolated_text_is_given_the_escapes_it_wrote() {
    match first_argument(&parsed("fn main() {\n    print($\"a\\nb {n}\")\n}\n")) {
        Expr::InterpString { parts, marks, .. } => {
            assert_eq!(*marks, 0);
            assert!(
                matches!(&parts[0], InterpolationPart::Text(text) if text == "a\nb "),
                "{:?}",
                parts[0]
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_formatter_escapes_what_a_line_cannot_hold() {
    let written = "fn main() {\n    print($\"a\\nb {n}\")\n}\n";
    assert_eq!(shaped(written), written);
}

#[test]
fn a_quote_written_in_an_interpolated_text_is_escaped_and_not_the_end() {
    let written = "fn main() {\n    print($\"said \\\"hi\\\"\")\n}\n";
    assert!(
        matches!(first_argument(&parsed(written)), Expr::InterpString { parts, .. }
            if matches!(&parts[0], InterpolationPart::Text(text) if text == "said \"hi\"")),
        "{:?}",
        first_argument(&parsed(written))
    );
    assert_eq!(shaped(written), written);
}

#[test]
fn a_brace_written_after_a_backslash_is_told_to_double_it() {
    let messages = told("fn main() {\n    print($\"a\\{b}\")\n}\n");
    assert_eq!(messages, vec!["`\\{` is not how a brace is written"]);
    match first_argument(&parsed_said("fn main() {\n    print($\"a\\{b}\")\n}\n")) {
        Expr::InterpString { parts, marks, .. } => {
            assert_eq!(*marks, 0);
            assert!(
                matches!(&parts[0], InterpolationPart::Text(text) if text == "a{b}"),
                "the brace stands for itself: {:?}",
                parts[0]
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_doubled_brace_is_one_brace_written_to_the_hole() {
    match first_argument(&parsed("fn main() {\n    print($\"{{n}}\")\n}\n")) {
        Expr::InterpString { parts, .. } => {
            assert!(
                matches!(&parts[0], InterpolationPart::Text(text) if text == "{n}"),
                "{:?}",
                parts[0]
            );
            assert_eq!(parts.len(), 1, "the braces are text, not a hole");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_hole_that_never_closes_says_the_marks_that_hold_a_quote() {
    let messages = told("fn main() {\n    print($\"{n\")\n}\n");
    assert_eq!(messages, vec!["an interpolated hole is missing its `}`"]);
}

#[test]
fn three_quotes_are_answered_with_the_marks_that_replace_them() {
    let messages = told("fn main() {\n    print(\"\"\"one\ntwo\"\"\")\n}\n");
    assert_eq!(messages, vec!["`\"\"\"` is not how a text is written"]);
}

fn parsed_said(source: &str) -> Program {
    let (sources, lexed) = lexed(source);
    dux_parser::parse(&sources, &lexed.tokens).program
}
