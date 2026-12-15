//! How a text is written between quotes, and what the formatter gives back.

use dux_ast::{Decl, Expr, InterpolationPart, Program, Stmt, StrKind};
use dux_source::SourceMap;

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
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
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
const OVER_LINES: &str = "fn main() {\n    print(\"\"\"one\ntwo\"\"\")\n}\n";
const HOLES_OVER_LINES: &str = "fn main() {\n    print($\"\"\"one\ntwo {n}\"\"\")\n}\n";
const QUOTE_IN_A_HOLE: &str = "fn main() {\n    print($\"\"\"said {said(\"hi\")}\"\"\")\n}\n";
const ONE_MARK_HOLE: &str = "fn main() {\n    print($\"one {n}\")\n}\n";

#[test]
fn three_quotes_write_a_text_that_runs_over_lines() {
    assert!(
        matches!(first_argument(&parsed(OVER_LINES)), Expr::Str { text, kind, .. }
            if text == "one\ntwo" && matches!(kind, StrKind::Triple)),
        "{:?}",
        first_argument(&parsed(OVER_LINES))
    );
}

#[test]
fn the_formatter_gives_back_the_lines_and_the_marks() {
    for written in [
        ONE_LINE,
        OVER_LINES,
        HOLES_OVER_LINES,
        QUOTE_IN_A_HOLE,
        ONE_MARK_HOLE,
    ] {
        assert_eq!(shaped(written), written, "written: {written}");
    }
}

#[test]
fn an_interpolation_between_three_quotes_keeps_its_marks() {
    match first_argument(&parsed(HOLES_OVER_LINES)) {
        Expr::InterpString { parts, triple, .. } => {
            assert!(triple, "the marks the program wrote are kept");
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
fn a_hole_may_hold_a_quote_when_the_text_wears_three_marks() {
    match first_argument(&parsed(QUOTE_IN_A_HOLE)) {
        Expr::InterpString { parts, triple, .. } => {
            assert!(triple);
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
            Expr::InterpString { triple: false, .. }
        ),
        "{:?}",
        first_argument(&parsed(ONE_MARK_HOLE))
    );
}
