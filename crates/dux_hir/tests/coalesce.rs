//! What `a ?? b` answers with: what `a` holds, or what `b` answers with when
//! there is nothing to take. Only an `Option` is stood in for; a `Result` owes
//! its failure a word of its own.

use dux_diag::{Diagnostic, Severity};
use dux_hir::{check, resolve};
use dux_source::SourceMap;

fn diagnose(source: &str) -> Vec<Diagnostic> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source.to_string());
    let lexed = dux_lexer::lex(&sources, file);
    let mut parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed
            .diagnostics
            .iter()
            .all(|d| d.code == dux_diag::code::UNSUPPORTED_IN_BUILD),
        "fixture must parse: {:?}",
        parsed.diagnostics
    );
    let resolved = resolve(&parsed.program);
    let mut found = resolved.diagnostics;
    found.extend(check(&mut parsed.program));
    found
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .cloned()
        .collect()
}

#[track_caller]
fn accepted(source: &str) {
    let found: Vec<String> = diagnose(source)
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    assert!(found.is_empty(), "expected no complaint, found {found:?}");
}

#[track_caller]
fn refused(source: &str, wanted: &str) {
    let found: Vec<String> = diagnose(source)
        .iter()
        .map(|diagnostic| match &diagnostic.help {
            Some(help) => format!("{} {help}", diagnostic.message),
            None => diagnostic.message.clone(),
        })
        .collect();
    assert!(
        found.iter().any(|message| message.contains(wanted)),
        "expected a complaint containing {wanted:?}, found {found:?}"
    );
}

const HEAD: &str = "fn found() -> Option<i64> {\n    return Some(3)\n}\n\n";
const TWO: &str = "fn other() -> Option<i64> {\n    return None\n}\n\n";

#[test]
fn standing_in_for_an_option_answers_with_what_it_holds() {
    accepted(&format!(
        "{HEAD}fn main() {{\n    n: i64 = found() ?? 0\n    print(n)\n}}\n"
    ));
}

#[test]
fn the_answer_is_not_the_option_anymore() {
    refused(
        &format!("{HEAD}fn main() {{\n    n: string = found() ?? 0\n}}\n"),
        "expected `string`, found",
    );
}

#[test]
fn what_stands_in_must_be_what_the_option_holds() {
    refused(
        &format!("{HEAD}fn main() {{\n    n := found() ?? \"nothing\"\n}}\n"),
        "expected `i64`, found `string`",
    );
}

#[test]
fn a_number_written_to_stand_in_takes_the_width_it_is_asked_for() {
    accepted(&format!(
        "{HEAD}fn main() {{\n    n: i64 = found() ?? 0\n    m: i64 = found() ?? 0 - 1\n    print(n + m)\n}}\n"
    ));
}

#[test]
fn a_stand_in_written_as_an_option_keeps_the_answer_an_option() {
    let source = format!(
        "{HEAD}{TWO}fn main() {{\n    n: Option<i64> = found() ?? other()\n    print(n)\n}}\n"
    );
    accepted(&source);
    let whole = format!("{HEAD}{TWO}fn main() {{\n    n: i64 = found() ?? other()\n}}\n");
    refused(&whole, "expected `i64`, found");
}

#[test]
fn a_row_of_doubled_marks_ends_with_what_it_holds() {
    let source = format!(
        "{HEAD}{TWO}fn main() {{\n    n: i64 = found() ?? other() ?? 0\n    print(n)\n}}\n"
    );
    accepted(&source);
}

#[test]
fn what_comes_before_a_doubled_mark_has_to_be_an_option() {
    refused("fn main() {\n    n := 5 ?? 0\n}\n", "is not one");
    refused(
        "struct Box {\n    size: i64,\n}\n\nfn main() {\n    n := Box { size: 1 } ?? Box { size: 2 }\n}\n",
        "is not one",
    );
}

#[test]
fn a_failure_is_not_the_same_as_nothing() {
    refused(
        "fn tried() -> Result<i64, i64> {\n    return Err(4)\n}\n\nfn main() {\n    n := tried() ?? 0\n}\n",
        "owes its failure a word",
    );
}

#[test]
fn a_chain_may_be_stood_in_for() {
    accepted(
        "struct Counter {\n    total: i64,\n}\n\nfn picked() -> Option<Counter> {\n    return None\n}\n\nfn main() {\n    n: i64 = picked().?total ?? 0\n    print(n)\n}\n",
    );
}

#[test]
fn what_a_doubled_mark_stands_in_for_is_read_only_when_it_is_needed() {
    let source = "fn found() -> Option<i64> {\n    return Some(3)\n}\n\nfn loud() -> i64 {\n    print(\"making one\")\n    return 0\n}\n\nfn main() {\n    print(found() ?? loud())\n}\n";
    accepted(source);
}
