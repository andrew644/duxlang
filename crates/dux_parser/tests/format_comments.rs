use dux_ast::fmt::format;
use dux_source::SourceMap;

fn shaped(source: &str) -> String {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    format(&parsed.program, &lexed.comments, source).text
}

fn buried(source: &str) -> usize {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source);
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    format(&parsed.program, &lexed.comments, source).lost.len()
}

#[test]
fn a_comment_above_a_declaration_stays_above_it() {
    assert_eq!(
        shaped("// the entry.\nfn main() {\n}\n"),
        "// the entry.\nfn main() {\n}\n"
    );
}

#[test]
fn a_comment_beside_a_statement_stays_beside_it() {
    assert_eq!(
        shaped("fn main() {\n    x := 1 // one, said plainly\n}\n"),
        "fn main() {\n    x := 1 // one, said plainly\n}\n"
    );
}

#[test]
fn a_comment_last_in_a_block_stays_in_it() {
    assert_eq!(
        shaped("fn main() {\n    x := 1\n    // the last word\n}\n"),
        "fn main() {\n    x := 1\n    // the last word\n}\n"
    );
}

#[test]
fn a_comment_above_a_field_or_an_arm_stays_above_it() {
    assert_eq!(
        shaped("struct P {\n    // how far right\n    x: f64,\n}\n"),
        "struct P {\n    // how far right\n    x: f64,\n}\n"
    );
    assert_eq!(
        shaped("fn main() {\n    match 1 {\n        // the only way\n        _ => x\n    }\n}\n"),
        "fn main() {\n    match 1 {\n        // the only way\n        _ => x,\n    }\n}\n"
    );
}

#[test]
fn a_comment_above_an_import_survives_it() {
    assert_eq!(
        shaped("package main\n// where the thing comes from.\nimport \"std/io\"\n"),
        "package main\n// where the thing comes from.\nimport \"std/io\"\n"
    );
}

#[test]
fn a_comment_inside_one_expression_is_reported_not_moved() {
    assert_eq!(
        buried("fn main() {\n    f(1, // between two arguments\n     2)\n}\n"),
        1
    );
}

#[test]
fn shaping_a_shaped_file_changes_nothing() {
    let once = shaped(
        "// the entry.\nfn main() {\n    // take one\n    x := 1 // one\n    match x {\n        _ => {}\n    }\n    // done\n}\n",
    );
    assert_eq!(shaped(&once), once);
}

#[test]
fn a_file_without_comments_shapes_as_it_always_did() {
    assert_eq!(
        shaped("package main\n\nfn main() {\n    x := 1\n}\n"),
        "package main\n\nfn main() {\n    x := 1\n}\n"
    );
}

#[test]
fn a_block_comment_above_a_declaration_keeps_every_line() {
    assert_eq!(
        shaped("/* what the entry does,\nin short. */\nfn main() {\n}\n"),
        "/* what the entry does,\nin short. */\nfn main() {\n}\n"
    );
}

#[test]
fn a_block_comment_beside_a_statement_stays_beside_it() {
    assert_eq!(
        shaped("fn main() {\n    x := 1 /* one, said plainly */\n}\n"),
        "fn main() {\n    x := 1 /* one, said plainly */\n}\n"
    );
}

#[test]
fn a_block_comment_moved_with_its_code_keeps_the_shape_it_was_written_in() {
    assert_eq!(
        shaped(
            "fn main() {\n        /* lined up\n           where it was written */\n    x := 1\n}\n",
        ),
        "fn main() {\n    /* lined up\n       where it was written */\n    x := 1\n}\n"
    );
}

#[test]
fn a_block_comment_above_a_field_stays_above_it() {
    assert_eq!(
        shaped("struct P {\n    /* how far right,\n       and how far up */\n    x: f64,\n}\n"),
        "struct P {\n    /* how far right,\n       and how far up */\n    x: f64,\n}\n"
    );
}

#[test]
fn a_block_comment_inside_one_expression_is_reported_not_moved() {
    assert_eq!(
        buried("fn main() {\n    f(1, /* between two arguments */\n     2)\n}\n"),
        1
    );
}

#[test]
fn shaping_a_file_of_block_comments_changes_nothing() {
    let once = shaped(
        "/* the entry. */\nfn main() {\n    /* one\n       two */\n    x := 1 /* one */\n    // said the other way\n}\n",
    );
    assert_eq!(shaped(&once), once);
}
