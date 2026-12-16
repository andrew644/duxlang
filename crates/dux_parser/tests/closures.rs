//! A `fn` written where a value goes: the parser keeps it as a literal, and
//! the lift settles it into a function of the scope that wrote it — or tells
//! why it cannot, when the body reads a name of the enclosing function.

use dux_ast::{Decl, Expr, Program, Stmt};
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

fn main_body(program: &Program) -> &Stmt {
    let Decl::Fn(main) = &program.decls[0] else {
        panic!("the fixture opens with a function");
    };
    &main.body.stmts[0]
}

#[test]
fn a_fn_written_where_a_value_goes_is_a_literal() {
    let program = parsed(
        "package main\n\
         fn main() {\n\
         \x20   f := fn (n: i32) -> i32 {\n\
         \x20       return n\n\
         \x20   }\n\
         }\n",
    );
    let Stmt::Binding {
        value: Some(Expr::FnLit { params, .. }),
        ..
    } = main_body(&program)
    else {
        panic!("the binding holds a `fn` literal");
    };
    assert_eq!(params.len(), 1);
}

#[test]
fn a_closure_that_reads_its_own_names_becomes_a_function() {
    let mut program = parsed(
        "package main\n\
         fn main() {\n\
         \x20   twice := fn (n: i64) -> i64 {\n\
         \x20       return n + n\n\
         \x20   }\n\
         }\n",
    );
    let captures = program.lift_closures();
    assert!(captures.is_empty(), "nothing belongs to `main`");
    assert_eq!(program.decls.len(), 2, "the closure stands beside `main`");
    let Decl::Fn(lifted) = &program.decls[1] else {
        panic!("the closure became a function");
    };
    assert_eq!(lifted.name.name, "closure$1");
    assert!(lifted
        .attributes
        .iter()
        .any(|attribute| attribute.name == "no_context"));
    let Stmt::Binding {
        value: Some(Expr::Unary { operand, .. }),
        ..
    } = main_body(&program)
    else {
        panic!("the literal became `&` the lifted function");
    };
    match operand.as_ref() {
        Expr::Ident { name, .. } => assert_eq!(name, "closure$1"),
        _ => panic!("the address names the lifted function"),
    }
}

#[test]
fn a_closure_that_reads_a_local_names_the_local_it_read() {
    let mut program = parsed(
        "package main\n\
         fn main() {\n\
         \x20   total: i64 = 0\n\
         \x20   step := fn (n: i64) {\n\
         \x20       total += n\n\
         \x20   }\n\
         }\n",
    );
    let captures = program.lift_closures();
    assert_eq!(captures.len(), 1);
    assert_eq!(captures[0].name, "total");
    assert_eq!(
        program.decls.len(),
        1,
        "a closure that cannot travel stays where it was written"
    );
}

#[test]
fn a_parameter_of_the_closure_is_its_own_even_when_the_function_said_it_too() {
    let mut program = parsed(
        "package main\n\
         fn main() {\n\
         \x20   total: i64 = 0\n\
         \x20   show := fn (total: i64) -> i64 {\n\
         \x20       return total\n\
         \x20   }\n\
         }\n",
    );
    let captures = program.lift_closures();
    assert!(
        captures.is_empty(),
        "the closure reads its own `total`, not `main`'s"
    );
}

#[test]
fn a_closure_reading_the_loop_it_stands_in_names_the_loop_variable() {
    let mut program = parsed(
        "package main\n\
         fn main() {\n\
         \x20   for row in rows {\n\
         \x20       echo := fn (n: i64) -> i64 {\n\
         \x20           return n + row\n\
         \x20       }\n\
         \x20   }\n\
         }\n",
    );
    let captures = program.lift_closures();
    assert_eq!(captures.len(), 1);
    assert_eq!(captures[0].name, "row");
}

#[test]
fn a_closure_inside_a_closure_reading_its_parameters_is_a_capture_too() {
    let mut program = parsed(
        "package main\n\
         fn main() {\n\
         \x20   outer := fn (n: i64) -> i64 {\n\
         \x20       inner := fn (m: i64) -> i64 {\n\
         \x20           return m + n\n\
         \x20       }\n\
         \x20       return inner(1)\n\
         \x20   }\n\
         }\n",
    );
    let captures = program.lift_closures();
    assert_eq!(captures.len(), 1);
    assert_eq!(captures[0].name, "n");
}

#[test]
fn a_closure_reading_a_global_or_a_named_function_travels_fine() {
    let mut program = parsed(
        "package main\n\
         global counter: i64 = 0\n\
         #[no_context]\n\
         fn answer() -> i64 {\n\
         \x20   return 6\n\
         }\n\
         fn main() {\n\
         \x20   work := fn (n: i64) -> i64 {\n\
         \x20       counter += n\n\
         \x20       return answer()\n\
         \x20   }\n\
         }\n",
    );
    let captures = program.lift_closures();
    assert!(
        captures.is_empty(),
        "file-level names travel with a bare address"
    );
}

#[test]
fn the_formatter_keeps_a_closure_as_it_was_spelled() {
    let program = parsed(
        "package main\n\
         fn main() {\n\
         \x20   f := fn (n: i32) -> i32 {\n\
         \x20       return n\n\
         \x20   }\n\
         }\n",
    );
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", "");
    let _ = file;
    let text = dux_ast::fmt::format(&program, &[], "package main\nfn main() {}\n").text;
    assert!(
        text.contains("fn (n: i32) -> i32 {"),
        "the closure prints in its own shape: {text}"
    );
}

#[test]
fn a_closure_parameter_may_be_written_without_its_type() {
    let program = parsed(
        "package main\n\
         fn main() {\n\
         \x20   f := fn (a, b: i32) {\n\
         \x20       a += b\n\
         \x20   }\n\
         }\n",
    );
    let Stmt::Binding {
        value: Some(Expr::FnLit { params, .. }),
        ..
    } = main_body(&program)
    else {
        panic!("the binding holds a `fn` literal");
    };
    assert_eq!(params.len(), 2);
    assert!(
        matches!(params[0].ty, dux_ast::Type::Infer { .. }),
        "the unwritten parameter waits for its type"
    );
    assert!(
        matches!(params[1].ty, dux_ast::Type::Named { .. }),
        "the written parameter keeps what it wrote"
    );
}

#[test]
fn a_named_function_parameter_still_writes_its_type() {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", "fn add(a, b) -> i32 { return a }\n");
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| d.message.starts_with("parameters are typed: `name: Type`")),
        "a declaration's parameters are still typed: {:?}",
        parsed.diagnostics
    );
}

#[test]
fn an_unwritten_parameter_prints_as_it_was_written() {
    let source = "package main\n\
                  fn main() {\n\
                  \x20   f := fn (n) { return n }\n\
                  }\n";
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    let printed = dux_ast::fmt::format(&parsed.program, &lexed.comments, source).text;
    assert!(
        printed.contains("fn (n) {"),
        "the printer keeps the parameter unwritten: {printed}"
    );
    let again = dux_parser::parse(&sources, &dux_lexer::lex(&sources, file).tokens);
    let again = dux_ast::fmt::format(&again.program, &lexed.comments, &printed).text;
    assert_eq!(again, printed, "the shape is its own canonical form");
}
