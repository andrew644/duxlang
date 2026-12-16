//! A chain written `found().?total` walks its tail only when what stands
//! before `.?` holds something, and answers with an `Option` either way.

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

const COUNTER: &str = "struct Counter {
    total: i64,
}

impl Counter {
    fn doubled(self: *Counter) -> i64 {
        return self.total * 2
    }
}

fn picked() -> Option<Counter> {
    return Some(Counter { total: 21 })
}

fn shown(choice: Option<i64>) {
    match choice {
        Some(v) => println(\"some\"),
        None => println(\"none\"),
    }
}
";

const HOLDERS: &str = "struct Counter {
    total: i64,
}

struct Holder {
    deep: Option<Counter>,
}

fn picked() -> Option<Holder> {
    return Some(Holder { deep: Some(Counter { total: 1 }) })
}

fn shown(choice: Option<i64>) {
    match choice {
        Some(v) => println(\"some\"),
        None => println(\"none\"),
    }
}
";

#[test]
fn a_chain_answers_with_an_option_of_what_it_reached() {
    accepted(&format!(
        "{COUNTER}\nfn main() {{\n    shown(picked().?total)\n}}\n"
    ));
}

#[test]
fn a_chain_needs_no_answer_from_the_function_it_stands_in() {
    accepted(&format!(
        "{COUNTER}\nfn main() {{\n    shown(picked().?total)\n}}\n"
    ));
}

#[test]
fn a_chain_may_reach_for_a_method() {
    accepted(&format!(
        "{COUNTER}\nfn main() {{\n    shown(picked().?doubled())\n}}\n"
    ));
}

#[test]
fn a_chain_through_a_pointer_holds_the_value_it_points_at() {
    let source = "struct Counter {
    total: i64,
}

fn picked() -> Option<*Counter> {
    return None
}

fn shown(choice: Option<i64>) {
    match choice {
        Some(v) => println(\"some\"),
        None => println(\"none\"),
    }
}

fn main() {
    shown(picked().?total)
}
";
    accepted(source);
}

#[test]
fn a_chain_that_ends_in_an_option_answers_with_that_one() {
    let source = "struct Deep {
    next: Option<i64>,
}

fn picked() -> Option<Deep> {
    return Some(Deep { next: Some(1) })
}

fn shown(choice: Option<i64>) {
    match choice {
        Some(v) => println(\"some\"),
        None => println(\"none\"),
    }
}

fn main() {
    shown(picked().?next)
}
";
    accepted(source);
    refused(
        &source.replace(
            "fn shown(choice: Option<i64>) {",
            "fn shown(choice: Option<Option<i64>>) {",
        ),
        "expected `Option<Option<i64>>`",
    );
}

#[test]
fn a_chain_written_across_two_options_answers_with_one_option() {
    accepted(&format!(
        "{HOLDERS}\nfn main() {{\n    shown(picked().?deep.?total)\n}}\n"
    ));
    refused(
        &format!("{HOLDERS}\nfn main() {{\n    shown(picked().?deep)\n}}\n"),
        "expected `Option<i64>`, found `Option<Counter>`",
    );
}

#[test]
fn a_chain_answers_with_a_value_rather_than_a_place() {
    refused(
        "struct Counter {
    total: i64,
}

fn picked() -> Option<Counter> {
    return Some(Counter { total: 1 })
}

fn main() {
    picked().?total = 2
}
",
        "`.?` answers with a value, not a place to write into",
    );
}

#[test]
fn a_chain_needs_an_option_to_reach_through() {
    refused(
        "struct Counter {
    total: i64,
}

fn main() {
    one := Counter { total: 1 }
    choice := one.?total
}
",
        "`.?` reaches through an `Option`, and `Counter` is not one",
    );
}

#[test]
fn a_result_hands_its_failure_back_rather_than_reaching_through() {
    refused(
        "struct Counter {
    total: i64,
}

fn picked() -> Result<Counter, string> {
    return Ok(Counter { total: 1 })
}

fn main() {
    choice := picked().?total
}
",
        "`.?` reaches through an `Option`",
    );
}

#[test]
fn what_a_chain_reaches_for_is_read_like_a_field_written_anywhere() {
    refused(
        "struct Counter {
    total: i64,
}

fn picked() -> Option<Counter> {
    return Some(Counter { total: 1 })
}

fn main() {
    choice := picked().?nope
}
",
        "`Counter` has no field `nope`",
    );
}
