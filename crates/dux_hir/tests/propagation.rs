//! `x?` takes what stands behind it and hands the failure out of the enclosing
//! function. The failure walks out unchanged, so the function it stands in has
//! to be one that answers with the same failure — or with a step written for
//! it. Nothing crosses between an `Option` and a `Result`: a `None` has no
//! reason to hand back, and an `Option` has nowhere to keep a reason.

use dux_diag::{Diagnostic, Severity};
use dux_hir::{check, resolve};
use dux_source::SourceMap;

fn diagnose(source: &str) -> Vec<Diagnostic> {
    let whole = if source.contains("fn main(") {
        source.to_string()
    } else {
        format!("{source}\nfn main() {{\n}}\n")
    };
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", whole);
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

const BAD: &str = "struct Bad {\n    why: i64,\n}\n\nfn fails() -> Result<i64, Bad> {\n    return Err(Bad { why: 3 })\n}\n\nfn held() -> Option<i64> {\n    return None\n}\n\n";

#[test]
fn a_mark_walks_a_failure_out_from_everywhere_it_can_stand() {
    accepted(&format!(
        "{BAD}fn bound() -> Result<i64, Bad> {{\n    n := fails()?\n    return Ok(n)\n}}\n\n\
         fn spoken() -> Result<i64, Bad> {{\n    println($\"got={{}}\", fails()?)\n    return Ok(0)\n}}\n\n\
         fn in_a_block() -> Result<i64, Bad> {{\n    total: i64 = 0\n    {{\n        one := fails()?\n        total = one\n    }}\n    return Ok(total)\n}}\n\n\
         fn in_a_loop(tries: i64) -> Result<i64, Bad> {{\n    total: i64 = 0\n    for i in 0..tries {{\n        total = total + fails()? + i\n    }}\n    return Ok(total)\n}}\n\n\
         fn handed() -> Result<i64, Bad> {{\n    return Ok(fails()? + 1)\n}}\n"
    ));
}

#[test]
fn a_mark_written_as_a_statement_walks_out_too() {
    accepted(&format!(
        "{BAD}fn spoken() -> Result<i64, Bad> {{\n    fails()?\n    return Ok(0)\n}}\n"
    ));
    accepted("fn held() -> Option<i64> {\n    return None\n}\n\nfn quiet() -> Option<i64> {\n    held()?\n    return Some(1)\n}\n");
}

#[test]
fn a_mark_walks_an_option_through_an_option() {
    accepted("fn held() -> Option<i64> {\n    return None\n}\n\nfn deeper() -> Option<i64> {\n    n := held()?\n    return Some(n + 1)\n}\n");
}

#[test]
fn a_mark_needs_nothing_written_around_the_value_it_leaves() {
    accepted(&format!(
        "{BAD}fn asked() -> Result<bool, Bad> {{\n    if fails()? > 0 {{\n        return Ok(true)\n    }}\n    return Ok(false)\n}}\n"
    ));
}

#[test]
fn a_missing_value_has_no_reason_to_hand_back() {
    refused(
        &format!(
            "{BAD}fn crossed() -> Result<i64, Bad> {{\n    n := held()?\n    return Ok(n)\n}}\n"
        ),
        "no reason to hand back",
    );
}

#[test]
fn a_failure_keeps_its_reason_when_it_walks_out() {
    refused(
        &format!(
            "{BAD}fn crossed() -> Option<i64> {{\n    n := fails()?\n    return Some(n)\n}}\n"
        ),
        "has nowhere to keep it",
    );
}

#[test]
fn a_function_that_answers_with_a_plain_type_takes_no_mark() {
    refused(
        &format!("{BAD}fn asked() -> i64 {{\n    return fails()?\n}}\n"),
        "hands a failure out of the function it stands in, and this one answers with `i64`",
    );
    refused(
        "fn held() -> Option<i64> {\n    return None\n}\n\nfn nothing() {\n    held()?\n}\n",
        "hands a failure out of the function it stands in",
    );
}

#[test]
fn a_mark_only_walks_the_two_it_knows() {
    refused(
        "fn plain() -> i64 {\n    return 3\n}\n\nfn asked() -> i64 {\n    return plain()?\n}\n",
        "walks `Result` and `Option`",
    );
}

#[test]
fn a_step_between_two_failures_is_written_once() {
    let written = "struct Bad {\n    why: i64,\n}\n\nimpl From {\n    fn from(e: Bad) -> string {\n        return \"bad\"\n    }\n}\n\nfn fails() -> Result<i64, Bad> {\n    return Err(Bad { why: 3 })\n}\n\nfn crossed() -> Result<i64, string> {\n    n := fails()?\n    return Ok(n)\n}\n";
    accepted(written);
    let bare = "struct Bad {\n    why: i64,\n}\n\nfn fails() -> Result<i64, Bad> {\n    return Err(Bad { why: 3 })\n}\n\nfn crossed() -> Result<i64, string> {\n    n := fails()?\n    return Ok(n)\n}\n";
    refused(
        bare,
        "`impl From<Bad, string>` with a `from` teaches `?` the step",
    );
}
