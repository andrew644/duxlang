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

/// The widths the checker wrote into `main`'s unwritten bindings.
fn widths(source: &str) -> Vec<(String, String)> {
    let (program, diagnostics) = checked(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let main = program
        .find_function("main")
        .expect("the fixture writes main");
    main.body
        .stmts
        .iter()
        .filter_map(|stmt| match stmt {
            dux_ast::Stmt::Binding {
                name, ty: Some(ty), ..
            } => Some((name.name.clone(), ty.spelled())),
            _ => None,
        })
        .collect()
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

#[test]
fn a_literal_waits_for_its_use_to_answer_the_width() {
    let source = "package main\n\
                  fn takes_i8(n: i8) -> i8 { return n }\n\
                  fn main() {\n    test := 5\n\
                  \x20   echo := takes_i8(test)\n\
                  \x20   println($\"{}\", echo)\n}";
    assert_eq!(
        widths(source),
        vec![("test".to_string(), "i8".to_string())],
        "the call that asked for `i8` answered the binding, and the answer was written down"
    );
}

#[test]
fn two_uses_that_answer_different_widths_are_said() {
    let source = "package main\n\
                  fn takes_i8(n: i8) -> i8 { return n }\n\
                  fn takes_u32(n: u32) -> u32 { return n }\n\
                  fn main() {\n    test := 5\n\
                  \x20   a := takes_i8(test)\n\
                  \x20   b := takes_u32(test)\n\
                  \x20   println($\"{} {}\", a, b)\n}";
    assert_eq!(
        codes(source),
        vec!["E0200"],
        "one binding is one width, and the second use contradicts the first"
    );
}

#[test]
fn a_literal_nothing_answers_falls_back_to_its_default() {
    let source = "package main\n\
                  fn main() {\n    n := 5\n    println($\"{}\", n)\n}";
    assert_eq!(
        widths(source),
        vec![("n".to_string(), "i32".to_string())],
        "with no use to answer, the customary width stands"
    );
}

#[test]
fn a_literal_answered_beyond_its_fits_is_said() {
    let source = "package main\n\
                  fn takes_i8(n: i8) -> i8 { return n }\n\
                  fn main() {\n    n := 5000\n\
                  \x20   m := takes_i8(n)\n\
                  \x20   println($\"{}\", m)\n}";
    assert_eq!(
        codes(source),
        vec!["E0204"],
        "5000 does not fit the width the use asked for"
    );
}

#[test]
fn a_float_literal_adopts_the_width_it_is_asked_for() {
    let source = "package main\n\
                  fn half(v: f32) -> f32 { return v / 2.0 }\n\
                  fn main() {\n    z := 2.5\n\
                  \x20   h := half(z)\n\
                  \x20   println($\"{}\", h)\n}";
    assert_eq!(
        widths(source),
        vec![("z".to_string(), "f32".to_string())],
        "the slot that asked for `f32` answered the waiting literal"
    );
}

#[test]
fn a_character_adopts_the_width_it_is_asked_for() {
    let source = "package main\n\
                  fn is_upper(b: u8) -> bool { return b >= 65 }\n\
                  fn main() {\n    b := 'A'\n\
                  \x20   up := is_upper(b)\n\
                  \x20   println($\"{}\", up)\n}";
    assert_eq!(
        widths(source),
        vec![("b".to_string(), "u8".to_string())],
        "the byte the parameter asked for is the width the character took"
    );
}

#[test]
fn a_name_written_over_a_binding_waits_with_it() {
    let source = "package main\n\
                  fn takes_i8(n: i8) -> i8 { return n }\n\
                  fn main() {\n    a := 5\n    b := a\n\
                  \x20   c := takes_i8(b)\n\
                  \x20   println($\"{} {}\", a, c)\n}";
    assert_eq!(
        widths(source),
        vec![
            ("a".to_string(), "i8".to_string()),
            ("b".to_string(), "i8".to_string()),
        ],
        "one binding written under two names waits and answers as one"
    );
}

#[test]
fn writing_a_literal_into_a_waiting_slot_keeps_it_waiting() {
    let source = "package main\n\
                  fn takes_i8(n: i8) -> i8 { return n }\n\
                  fn main() {\n    n := 5\n    n = 7\n\
                  \x20   m := takes_i8(n)\n\
                  \x20   println($\"{}\", m)\n}";
    assert_eq!(
        widths(source),
        vec![("n".to_string(), "i8".to_string())],
        "a written number answers no width; the call still does"
    );
}

#[test]
fn a_compound_assignment_ends_the_wait_at_the_default() {
    let source = "package main\n\
                  fn takes_i8(n: i8) -> i8 { return n }\n\
                  fn main() {\n    n := 5\n    n += 1\n\
                  \x20   m := takes_i8(n)\n\
                  \x20   println($\"{}\", m)\n}";
    assert_eq!(
        codes(source),
        vec!["E0200"],
        "arithmetic through the slot makes it a real `i32`"
    );
}

#[test]
fn a_type_parameter_answers_a_waiting_literal_with_its_default() {
    let source = "package main\n\
                  fn big<T>(a: T, b: T) -> T { return if a > b { a } else { b } }\n\
                  fn main() {\n    n := 5\n\
                  \x20   m := big(n, 9)\n\
                  \x20   println($\"{}\", m)\n}";
    assert_eq!(
        widths(source),
        vec![("n".to_string(), "i32".to_string())],
        "the instantiation needs a concrete type and takes the default"
    );
}
