//! An argument may be written with the name of the parameter it stands for.
//! The names are matched; the order the parameters were written in is kept.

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

const SHIFT: &str = "fn shift(value: i64, by: i64, bits: i64) -> i64 {
    return value + by + bits
}
";

fn main_using(call: &str) -> String {
    format!("package main\n\n{SHIFT}\nfn main() {{\n    shift({call})\n}}\n")
}

#[test]
fn every_argument_wearing_its_parameter_is_taken() {
    accepted(&main_using("value=1, by=2, bits=3"));
}

#[test]
fn some_arguments_may_wear_a_name_and_some_may_not() {
    accepted(&main_using("value=1, 2, bits=3"));
}

#[test]
fn no_argument_need_wear_a_name() {
    accepted(&main_using("1, 2, 3"));
}

#[test]
fn a_name_no_parameter_answers_to_is_refused() {
    refused(
        &main_using("value=1, amount=2, bits=3"),
        "`shift` has no parameter `amount`",
    );
}

#[test]
fn arguments_go_where_the_parameters_were_written() {
    refused(
        &main_using("by=2, value=1, bits=3"),
        "`by` is not the parameter written here",
    );
}

#[test]
fn a_parameter_takes_one_argument() {
    refused(
        &main_using("value=1, value=2, bits=3"),
        "`shift` already took `value` as an argument",
    );
}

#[test]
fn a_methods_receiver_is_written_before_the_dot_and_never_named() {
    accepted(
        "struct Point {
    x: i64,
}

impl Point {
    fn moved(self: Point, dx: i64, dy: i64) -> Point {
        return Point { x: self.x + dx }
    }
}

fn main() {
    p := Point { x: 1 }
    q := p.moved(dx=2, dy=3)
    print($\"{}\", q.x)
}
",
    );
    refused(
        "struct Point {
    x: i64,
}

impl Point {
    fn moved(self: Point, dx: i64, dy: i64) -> Point {
        return Point { x: self.x + dx }
    }
}

fn main() {
    p := Point { x: 1 }
    q := p.moved(x=2, dy=3)
    print($\"{}\", q.x)
}
",
        "the parameters are `dx`, `dy`",
    );
}

#[test]
fn a_generic_function_matches_names_as_well() {
    accepted(
        "fn pick<T>(first: T, second: T) -> T {
    return first
}

fn main() {
    print($\"{}\", pick(first=1, second=2))
}
",
    );
    refused(
        "fn pick<T>(first: T, second: T) -> T {
    return first
}

fn main() {
    print($\"{}\", pick(second=1, first=2))
}
",
        "`second` is not the parameter written here",
    );
}

#[test]
fn a_built_in_word_has_no_parameters_to_name() {
    refused(
        "fn main() {
    print(what=1)
}
",
        "`print` has no parameter `what` to match",
    );
}

#[test]
fn a_value_being_called_carries_no_names_to_answer() {
    refused(
        "fn twice(value: i64) -> i64 {
    return value * 2
}

fn main() {
    pick := twice
    print($\"{}\", pick(amount=3))
}
",
        "an argument name has no parameter to match here",
    );
}

#[test]
fn a_variant_hands_out_a_value_and_not_a_parameter_list() {
    refused(
        "enum Colour {
    Rgb { r: u8, g: u8, b: u8 },
}

fn main() {
    c := Colour::Rgb(red=1, g=2, b=3)
    print($\"{}\", c)
}
",
        "`Colour::Rgb` was written with fields, not parameters",
    );
    refused(
        "enum Shape {
    Circle(f64),
}

fn main() {
    s := Shape::Circle(radius=2.0)
    print($\"{}\", s)
}
",
        "`Shape::Circle` has no parameter `radius` to match",
    );
}
