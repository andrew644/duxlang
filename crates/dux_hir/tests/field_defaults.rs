//! A `struct` field may be written with what it stands for: `size: i32 = 8`.
//! A record value may then leave that field out, and the default stands for
//! it. A field written without one must be written at every value.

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
    value: i64 = 0,
    name: string = \"counter\",
}
";

#[test]
fn a_value_may_leave_out_every_field_that_was_written_with_a_default() {
    accepted(&format!(
        "{COUNTER}\nfn main() {{\n    a := Counter {{}}\n    println($\"{{}}\", a.value)\n}}\n"
    ));
    accepted(&format!(
        "{COUNTER}\nfn main() {{\n    b := Counter {{ value: 3 }}\n    println($\"{{}}\", b.name)\n}}\n"
    ));
}

#[test]
fn a_field_written_without_a_default_is_still_owed() {
    refused(
        "struct Pair {
    left: i32,
    right: i32 = 7,
}

fn main() {
    p := Pair { right: 1 }
    println($\"{}\", p.left)
}
",
        "is written without the field `left`",
    );
}

#[test]
fn a_default_is_read_against_the_type_of_its_field() {
    refused(
        "struct Counter {
    value: i64 = \"not a number\",
}

fn main() {
    c := Counter {}
    println($\"{}\", c.value)
}
",
        "",
    );
}

#[test]
fn a_default_names_the_outside_not_another_field() {
    refused(
        "struct Pair {
    left: i32,
    right: i32 = left,
}

fn main() {
    p := Pair { left: 1 }
    println($\"{}\", p.right)
}
",
        "cannot find `left` in this scope",
    );
}

#[test]
fn a_generic_record_writes_no_defaults() {
    refused(
        "struct Box<T> {
    value: T = 0,
}

fn main() {
    b := Box<i32> { value: 1 }
    println($\"{}\", b.value)
}
",
        "type parameters and a default field",
    );
}

#[test]
fn a_default_may_name_a_constant_and_a_global() {
    accepted(
        "const ROOM: i64 = 8

global spare: i64 = 1

struct Bucket {
    room: i64 = ROOM,
    extra: i64 = spare,
}

fn main() {
    b := Bucket {}
    println($\"{} {}\", b.room, b.extra)
}
",
    );
}
