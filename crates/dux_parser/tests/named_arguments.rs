//! An argument written `base=5` wears the name of the parameter it stands for.

use dux_ast::{BinaryOp, Decl, Expr, Program, Stmt};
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
    let program = parsed(source);
    dux_ast::fmt::format(&program, &lexed.comments, source).text
}

/// The arguments of the first call the program makes.
fn arguments(program: &Program) -> &[Expr] {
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
                return args;
            }
        }
    }
    panic!("no call in the fixture")
}

const NAMED: &str = "fn main() {\n    pow(base=5, exponent=2)\n}\n";
const MIXED: &str = "fn main() {\n    pow(base=5, 2)\n}\n";

#[test]
fn an_argument_wears_the_name_it_stands_for() {
    let program = parsed(NAMED);
    let args = arguments(&program);
    assert_eq!(args.len(), 2);
    for (index, wanted) in [("base", 5_u128), ("exponent", 2)].iter().enumerate() {
        match &args[index] {
            Expr::NamedArg { name, value, .. } => {
                assert_eq!(name.name, wanted.0);
                assert!(
                    matches!(**value, Expr::Int { value: written, .. } if written == wanted.1),
                    "{value:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn the_formatter_gives_the_name_back() {
    for written in [NAMED, MIXED] {
        assert_eq!(shaped(written), written, "written: {written}");
    }
}

#[test]
fn a_name_on_an_argument_is_not_an_assignment() {
    let program = parsed("fn main() {\n    pow(a == b, c)\n}\n");
    let args = arguments(&program);
    assert!(
        matches!(
            &args[0],
            Expr::Binary {
                op: BinaryOp::Eq,
                ..
            }
        ),
        "{:?}",
        args[0]
    );
    assert!(matches!(&args[1], Expr::Ident { .. }), "{:?}", args[1]);
}

#[test]
fn a_name_beside_values_stays_one_argument() {
    let program = parsed(MIXED);
    let args = arguments(&program);
    assert_eq!(args.len(), 2, "the names do not change how many");
    assert!(matches!(&args[0], Expr::NamedArg { .. }));
    assert!(matches!(&args[1], Expr::Int { .. }));
}
