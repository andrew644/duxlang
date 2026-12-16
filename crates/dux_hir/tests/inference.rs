//! Types the program may leave unwritten: a `fn` written where a value goes
//! takes its parameters from the place it lands in or the call that hands it
//! over, and answers with what its `return`s answer.

use dux_diag::Diagnostic;
use dux_hir::{check, resolve};
use dux_source::SourceMap;

fn checked(source: &str) -> (dux_ast::Program, Vec<Diagnostic>) {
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
    // The compiler proper lifts a `fn` written where a value goes before it
    // reads a single name; a check that is to see what the program sees has
    // to settle the same functions into place.
    let captures = parsed.program.lift_closures();
    assert!(captures.is_empty(), "fixture must not capture");
    let resolved = resolve(&parsed.program);
    assert!(
        resolved.diagnostics.is_empty(),
        "checker fixtures must resolve cleanly first: {:?}",
        resolved.diagnostics
    );
    let diagnostics = check(&mut parsed.program);
    (parsed.program, diagnostics)
}

fn codes(source: &str) -> Vec<&'static str> {
    let (_, diagnostics) = checked(source);
    diagnostics.iter().map(|d| d.code).collect()
}

#[test]
fn a_slot_answers_a_closure_its_parameters_and_its_answer() {
    let source = "package main\n\
                  fn take(f: fn(i64) -> i64) -> i64 {\n    return f(2)\n}\n\
                  fn main() { println($\"{}\", take(fn (n) { return n + 1 })) }";
    assert_eq!(
        codes(source),
        Vec::<&'static str>::new(),
        "the slot says what `n` holds and what the `fn` answers"
    );
}

#[test]
fn a_call_answers_the_closure_bound_without_types() {
    let source = "package main\n\
                  fn main() {\n    twice := fn (n) { return n + n }\n\
                  \x20   println($\"{}\", twice(4))\n}";
    let (program, diagnostics) = checked(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let closure = program
        .find_function("closure$1")
        .expect("the literal became a function");
    let dux_ast::Type::Named { name, .. } = &closure.params[0].ty else {
        panic!("the call answered the parameter a named type");
    };
    assert_eq!(name, "i32", "the argument the call wrote defaults to `i32`");
    assert_eq!(
        closure.return_ty.as_ref().map(|t| t.spelled()),
        Some("i32".to_string()),
        "the `return` answered for the function"
    );
}

#[test]
fn a_void_slot_answers_a_closure_that_answers_nothing() {
    let source = "package main\n\
                  global tally: i64 = 0\n\
                  fn use_it(f: fn(i64)) { f(3) }\n\
                  fn main() { use_it(fn (n) { tally += n }) }";
    assert_eq!(
        codes(source),
        Vec::<&'static str>::new(),
        "a `fn` with no answer stands where a `fn(i64)` is asked for"
    );
}

#[test]
fn nested_closures_answer_one_another_in_order() {
    let source = "package main\n\
                  fn main() {\n    outer := fn (n) {\n\
                  \x20       inner := fn (m) { return m * 10 }\n\
                  \x20       return inner(n) + 1\n    }\n\
                  \x20   println($\"{}\", outer(4))\n}";
    assert_eq!(
        codes(source),
        Vec::<&'static str>::new(),
        "the inner `fn` answers before the outer one leans on it"
    );
}

#[test]
fn nothing_answers_a_parameter_no_call_reaches() {
    let source = "package main\n\
                  fn main() {\n    loud := fn (n) { return n * 2 }\n\
                  \x20   println($\"{}\", loud())\n}";
    let found = codes(source);
    assert!(
        found.contains(&"E0208"),
        "nothing told the `fn` what `n` holds: {found:?}"
    );
    assert!(
        found.contains(&"E0112"),
        "the call leaves out what the `fn` would need: {found:?}"
    );
}

#[test]
fn two_calls_that_answer_differently_are_said() {
    let source = "package main\n\
                  fn main() {\n    twice := fn (n) { return n + n }\n\
                  \x20   a := twice(2)\n\
                  \x20   b := twice(\"two\")\n\
                  \x20   println($\"{} {}\", a, b)\n}";
    let found = codes(source);
    assert_eq!(
        found,
        vec!["E0201"],
        "the second call contradicts the first: {found:?}"
    );
}

#[test]
fn a_body_that_refuses_its_slot_is_said() {
    let source = "package main\n\
                  fn take(f: fn(i64) -> i64) -> i64 { return f(2) }\n\
                  fn main() { println($\"{}\", take(fn (n) { return \"text\" })) }";
    assert_eq!(
        codes(source),
        vec!["E0201"],
        "the slot asked for `i64` and the body answers `string`"
    );
}

#[test]
fn a_closure_leaning_on_its_own_call_writes_its_answer() {
    let source = "package main\n\
                  fn main() {\n    down := fn (n) {\n\
                  \x20       if n < 1 {\n            return 0\n        }\n\
                  \x20       return n\n    }\n\
                  \x20   println($\"{}\", down(3))\n}";
    assert_eq!(
        codes(source),
        Vec::<&'static str>::new(),
        "every `return` says `i32`, which is the answer"
    );
}
