//! A parameter may be written with what it stands for when the call leaves its
//! argument out. Only the last parameters are written that way, and only they
//! may be left out.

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

const LOG: &str = "fn log(message: string, times: i64 = 1, loud: bool = false) -> i64 {
    return times
}
";

fn main_using(call: &str) -> String {
    format!("package main\n\n{LOG}\nfn main() {{\n    log({call});\n}}\n")
}

#[test]
fn a_call_may_leave_out_the_arguments_written_with_a_default() {
    accepted(&main_using("\"hi\""));
    accepted(&main_using("\"hi\", 2"));
    accepted(&main_using("\"hi\", 2, true"));
}

#[test]
fn an_argument_owed_by_the_parameter_list_cannot_be_left_out() {
    refused(
        &main_using(""),
        "`log` needs 1 argument, and takes at most 3 arguments",
    );
}

#[test]
fn an_argument_left_out_is_named_by_what_it_was_written_for() {
    let found = diagnose(&main_using(""));
    let missing = found
        .iter()
        .find(|diagnostic| {
            diagnostic
                .label
                .as_deref()
                .is_some_and(|label| label.contains("is missing"))
        })
        .expect("a complaint naming the missing argument");
    let label = missing
        .label
        .clone()
        .expect("the label says what is missing");
    assert!(label.contains("message: string"), "{label}");
    assert!(
        !label.contains("times"),
        "a parameter written with a default is not owed: {label}"
    );
    let help = missing
        .help
        .clone()
        .expect("the complaint says what to write");
    assert!(help.contains("message: string"), "{help}");
}

#[test]
fn an_argument_beyond_the_parameter_list_is_still_refused() {
    refused(
        &main_using("\"hi\", 2, true, 4"),
        "`log` takes at most 3 arguments",
    );
}

#[test]
fn every_parameter_may_be_written_with_a_default() {
    accepted(
        "package main

fn banner(text: string = \"\", wide: i64 = 8) -> i64 {
    return wide
}

fn main() {
    banner();
    banner(\"x\");
    banner(\"x\", 2);
}
",
    );
}

#[test]
fn a_parameter_written_without_a_default_may_not_follow_one() {
    refused(
        "package main

fn pick(first: i64, second: i64 = 1, third: i64) -> i64 {
    return first
}

fn main() {
    pick(1);
}
",
        "`pick` has `third` written without a default after `second`",
    );
}

#[test]
fn a_default_may_not_stand_for_a_parameter_of_the_same_function() {
    refused(
        "package main

fn add(first: i64, second: i64 = first) -> i64 {
    return second
}

fn main() {
    add(1);
}
",
        "`first` is a parameter of the same function",
    );
}

#[test]
fn a_default_is_read_as_what_its_parameter_asks_for() {
    refused(
        "package main

fn add(first: i64, second: i64 = \"two\") -> i64 {
    return second
}

fn main() {
    add(1);
}
",
        "expected `i64`, found `string`",
    );
}

#[test]
fn a_default_may_name_a_constant_or_a_call() {
    accepted(
        "package main

const WIDTH: i64 = 8

struct Box { width: i64 }

fn default_box() -> Box {
    return Box { width: 1 }
}

fn laid_out(inner: Box = default_box(), margin: i64 = WIDTH) -> i64 {
    return inner.width + margin
}

fn main() {
    laid_out();
}
",
    );
}

#[test]
fn a_method_may_be_written_with_a_default() {
    accepted(
        "package main

struct Tally { total: i64 }

impl Tally {
    fn shown(self: Tally, lead: string, tail: string = \"!\") {
        lead;
        tail;
        self.total;
    }
}

fn main() {
    t := Tally { total: 1 }
    t.shown(\"n\")
    t.shown(\"n\", \"?\")
}
",
    );
}

#[test]
fn a_method_that_owes_an_argument_says_what_it_needs() {
    refused(
        "package main

struct Tally { total: i64 }

impl Tally {
    fn shown(self: Tally, lead: string, tail: string = \"!\") {
        lead;
        tail;
        self.total;
    }
}

fn main() {
    t := Tally { total: 1 }
    t.shown()
}
",
        "`Tally.shown` needs 1 argument, and takes at most 2 arguments",
    );
}

#[test]
fn a_trait_writes_no_default() {
    refused(
        "package main

trait Shape {
    fn area(self: Shape, scale: i64 = 2) -> i64
}

fn main() {
    print(\"x\\n\")
}
",
        "`Shape.area` takes every argument its list names",
    );
}

#[test]
fn an_implementation_of_a_trait_writes_no_default() {
    refused(
        "package main

trait Shape {
    fn area(self: Shape, scale: i64) -> i64
}

struct Square { side: i64 }

impl Shape for Square {
    fn area(self: Square, scale: i64 = 2) -> i64 {
        return self.side * scale
    }
}

fn main() {
    print(\"x\\n\")
}
",
        "`Square.area` takes every argument its list names",
    );
}

#[test]
fn a_c_declaration_takes_every_argument_it_names() {
    refused(
        "package main

extern \"C\" {
    fn puts(s: *u8 = 0) -> i32;
}

fn main() {
    print(\"x\\n\")
}
",
        "`puts` takes every argument its list names",
    );
}

#[test]
fn a_function_written_with_type_parameters_writes_no_default() {
    refused(
        "package main

fn pick<T>(first: T, second: T = first) -> T {
    return first
}

fn main() {
    pick(1);
}
",
        "`pick` is written with type parameters and a default argument",
    );
}

#[test]
fn a_receiver_is_never_left_out() {
    refused(
        "package main

struct Tally { total: i64 }

impl Tally {
    fn shown(self: Tally = Tally { total: 0 }) -> i64 {
        return self.total
    }
}

fn main() {
    print(\"x\\n\")
}
",
        "`Tally.shown` is a receiver, which is never left out",
    );
}

#[test]
fn an_argument_may_wear_a_name_and_the_default_still_stands() {
    accepted(&main_using("\"hi\", times=2"));
}
