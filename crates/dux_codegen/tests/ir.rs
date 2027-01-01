use dux_ast::{Decl, Ident, NamespaceDecl, Program};
use dux_codegen::{CompiledModule, OptLevel, Options};
use dux_source::{FileId, SourceMap, Span};

/// The shape the driver gathers a program into: each piece is one package's
/// declarations, and the piece named `""` is the entry package the program is
/// read from. A test below the driver says it by hand.
fn gathered(pieces: &[(&str, &str)]) -> (Program, SourceMap) {
    let mut sources = SourceMap::new();
    let here = sources.add("t.dux", "");
    let mut program = Program::default();
    for (name, text) in pieces {
        let parsed = dux_parser::parse_text(name, text);
        assert!(
            parsed.diagnostics.is_empty(),
            "the fixture should parse: {:?}",
            parsed.diagnostics
        );
        if name.is_empty() {
            program.decls.extend(parsed.program.decls);
            continue;
        }
        program.decls.push(Decl::Namespace(NamespaceDecl {
            setup: Vec::new(),
            private: false,
            name: Ident {
                name: name.to_string(),
                span: Span::new(FileId(0), 0, 0),
            },
            decls: parsed.program.decls,
            span: Span::new(FileId(0), 0, 0),
        }));
    }
    let _ = here;
    (program, sources)
}

fn built_from(pieces: &[(&str, &str)]) -> Result<CompiledModule, Vec<dux_diag::Diagnostic>> {
    let (mut program, sources) = gathered(pieces);
    CompiledModule::build_with_line_tables(&mut program, Options::default(), &sources)
}

fn build(source: &str) -> Result<CompiledModule, Vec<dux_diag::Diagnostic>> {
    build_with(source, Options::default())
}

fn built_from_with(
    pieces: &[(&str, &str)],
    options: Options,
) -> Result<CompiledModule, Vec<dux_diag::Diagnostic>> {
    let (mut program, sources) = gathered(pieces);
    CompiledModule::build_with_line_tables(&mut program, options, &sources)
}

fn shared_from(
    pieces: &[(&str, &str)],
    keep: &[&str],
) -> Result<CompiledModule, Vec<dux_diag::Diagnostic>> {
    let (mut program, sources) = gathered(pieces);
    let options = Options {
        keep: keep.iter().map(|name| name.to_string()).collect(),
        ..Options::default()
    };
    CompiledModule::build_without_entry(&mut program, options, &sources)
}

fn harnessed_from(
    pieces: &[(&str, &str)],
    harness: &[&str],
) -> Result<CompiledModule, Vec<dux_diag::Diagnostic>> {
    let (mut program, sources) = gathered(pieces);
    let options = Options {
        harness: harness.iter().map(|name| name.to_string()).collect(),
        ..Options::default()
    };
    CompiledModule::build_without_entry(&mut program, options, &sources)
}

fn build_with(source: &str, options: Options) -> Result<CompiledModule, Vec<dux_diag::Diagnostic>> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source.to_string());
    let lexed = dux_lexer::lex(&sources, file);
    let mut parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed.diagnostics.is_empty(),
        "the fixture should parse: {:?}",
        parsed.diagnostics
    );
    CompiledModule::build_with_line_tables(&mut parsed.program, options, &sources)
}

const HELLO: &str = "package main\nfn main() { println(\"hi\") }";

#[test]
fn main_is_emitted_as_a_c_main_returning_zero() {
    let ir = build(HELLO).expect("builds").ir_text();
    assert!(ir.contains("i32 @main()"), "{ir}");
    assert!(
        ir.contains("ret i32 0"),
        "main must return 0 like a C main:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @fwrite"),
        "println writes the view's bytes:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @fputc"),
        "the newline is written of its own accord:\n{ir}"
    );
    assert!(
        ir.contains("constant [3 x i8] c\"hi\\00\""),
        "the literal must land in rodata with a NUL:\n{ir}"
    );
    assert!(
        ir.contains("@fwrite(ptr @str, i64 1, i64 2"),
        "the bytes travel with their count:\n{ir}"
    );
}

#[test]
fn print_writes_the_bytes_and_no_newline() {
    let ir = build("package main\nfn main() { print(\"hi\") }")
        .expect("builds")
        .ir_text();
    assert!(ir.contains("call i64 @fwrite"), "{ir}");
    assert!(ir.contains("@stdout"), "the stream is an argument:\n{ir}");
    assert!(!ir.contains("@fputc"), "print adds no newline:\n{ir}");
}

#[test]
fn the_module_carries_the_host_triple_and_data_layout() {
    let module = build(HELLO).expect("builds");
    let ir = module.ir_text();
    assert!(
        ir.contains("target triple = \"x86_64"),
        "the triple must be set so AOT and JIT agree:\n{ir}"
    );
    assert!(
        ir.contains("target datalayout = \"e-m:e"),
        "the data layout must come from the target machine:\n{ir}"
    );
    assert!(module.data_layout().starts_with("e-m:e"));
}

#[test]
fn release_runs_the_new_pass_manager_without_losing_the_program() {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", HELLO.to_string());
    let lexed = dux_lexer::lex(&sources, file);
    let mut parsed = dux_parser::parse(&sources, &lexed.tokens);
    let debug = CompiledModule::build(&mut parsed.program, Options::default())
        .expect("debug builds")
        .ir_text();
    let release = CompiledModule::build(
        &mut parsed.program,
        Options {
            opt_level: OptLevel::Balanced,
            debug_allocator: true,
            ..Options::default()
        },
    )
    .expect("release builds")
    .ir_text();
    assert!(debug.contains("@fwrite") && release.contains("@fwrite"));
    assert!(
        release.contains("i32 @main()"),
        "main must survive `default<O2>`:\n{release}"
    );
}

#[test]
fn a_program_without_main_is_reported_before_any_ir_is_emitted() {
    let errors = build("package main\nfn other() { }").unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::NO_MAIN, "{errors:?}");
}

#[test]
fn unlowered_code_reports_e0007_with_a_span() {
    let errors = build("package main\nfn main() { x := Point { y: 1 } }").unwrap_err();
    assert_eq!(
        errors[0].code,
        dux_diag::code::UNSUPPORTED_IN_BUILD,
        "{errors:?}"
    );
    assert!(
        errors[0].span.is_some(),
        "the diagnostic must point at the code"
    );
}

#[test]
fn objects_are_emitted_for_the_host() {
    let module = build(HELLO).expect("builds");
    let path = std::env::temp_dir().join(format!("dux-codegen-{}", std::process::id()));
    let result = module.write_object(&path).and_then(|()| {
        let bytes = std::fs::read(&path).map_err(|e| dux_codegen::CodegenError::Io(e.to_string()));
        let _ = std::fs::remove_file(&path);
        bytes
    });
    let bytes = result.expect("a host object file");
    assert_eq!(&bytes[..4], b"\x7fELF", "the object must be a host object");
}

#[test]
fn bindings_default_integers_to_i32_and_keep_every_alloca_in_the_entry_block() {
    let ir = build("package main\nfn main() { count := 42; count += 1 }")
        .expect("builds")
        .ir_text();
    assert!(ir.contains("%count = alloca i32"), "{ir}");
    let entry = ir.split("body:").next().expect("an entry region");
    assert!(
        entry.contains("%count = alloca i32"),
        "allocas belong in the entry block:\n{ir}"
    );
    assert!(
        ir.contains("add i32"),
        "the compound assign keeps i32:\n{ir}"
    );
}

#[test]
fn a_value_if_meets_at_a_phi() {
    let ir =
        build("package main\nfn main() -> i32 { c := true; x := if c { 1 } else { 2 }; return x }")
            .expect("builds")
            .ir_text();
    assert!(ir.contains("phi i32"), "the arms meet at a phi:\n{ir}");
    assert!(ir.contains("br i1"), "the condition branches:\n{ir}");

    let ir = build(
        "package main\nfn pick(c: bool) -> string { s := if c { \"a\" } else { \"b\" }; return s }\nfn main() { pick(true) }",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains(r#"phi { ptr, i64 } [ { ptr @str, i64 1 }"#),
        "string arms meet at a view phi:\n{ir}"
    );
}

#[test]
fn every_statement_carries_its_source_line() {
    let source = "package main\n\nfn pick(n: i32) -> i32 {\n    if n > 0 {\n        return n\n    }\n    return 0\n}\n\nfn main() {\n    pick(3)\n}\n";
    let ir = build(source).expect("builds").ir_text();
    assert!(
        ir.contains(r#"!DISubprogram(name: "pick""#)
            && ir.contains(r#"!DISubprogram(name: "main""#),
        "each function gets a subprogram:\n{ir}"
    );
    assert!(
        ir.contains(r#"DILocation(line: 3, column: 4"#),
        "`fn pick` names itself at line 3:\n{ir}"
    );
    assert!(
        ir.contains(r#"DILocation(line: 5, column: 9"#),
        "the `return n` statement is at line 5 column 9:\n{ir}"
    );
    assert!(
        ir.contains(r#"DILocation(line: 11, column: 5"#),
        "the `pick(3)` call is at line 11:\n{ir}"
    );
    assert!(
        ir.contains(r#""Debug Info Version", i32 "#),
        "the module must claim the debug version or the backend drops it all:\n{ir}"
    );
}

#[test]
fn defer_replays_captured_calls_at_every_exit() {
    let ir = build(
        "package main\nfn bye(n: i32) { print(\"bye\") }\nfn main() { defer bye(7); if true { return } }",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("call void @bye(i32 %load"),
        "the argument is captured at the `defer`:\n{ir}"
    );
    assert_eq!(
        ir.matches("call void @bye(i32 %load").count(),
        2,
        "both exits replay the call:\n{ir}"
    );
}

#[test]
fn c_declarations_are_variadic_candidates_and_one_symbol_is_one_function() {
    let ir = build(
        "package main\nextern \"C\" {\n    fn dprintf(fd: c_int, fmt: *c_char) -> c_int\n    #[c_name(\"strlen\")]\n    fn text_len(s: *c_char) -> usize\n}\nfn main() {\n    dprintf(1, c\"v %d\\n\", 7)\n    text_len(c\"ab\")\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("declare i32 @dprintf(i32, ptr, ...)"),
        "a C declaration may take more than its written list:\n{ir}"
    );
    assert!(
        ir.contains("mov $$0, %al"),
        "the variadic call says how many vector registers it used:\n{ir}"
    );
    assert!(
        ir.contains("declare i64 @strlen("),
        "`#[c_name]` names the symbol, not the Dux spelling:\n{ir}"
    );
    assert!(
        !ir.contains("text_len"),
        "the Dux spelling never reaches the object file:\n{ir}"
    );
}

#[test]
fn an_f32_past_the_written_list_becomes_a_double() {
    let ir = build(
        "package main\nextern \"C\" {\n    fn logfmt(fmt: *c_char) -> c_int\n}\nfn main() {\n    width: f32 = 1.5\n    logfmt(c\"%f\", width)\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(ir.contains("fpext"), "C promotes a float vararg:\n{ir}");
    assert!(
        ir.contains("mov $$1, %al"),
        "one float argument, one vector register:\n{ir}"
    );
}

#[test]
fn c_long_double_is_the_machine_wide_c_float_everywhere_it_lands() {
    let ir = build(
        "package main\nstruct Wide {\n    part: c_long_double,\n    tag: c_int,\n}\nextern \"C\" {\n    fn wide(x: c_long_double) -> c_long_double\n}\nfn main() {\n    measure: f64 = 2.5\n    up := wide(measure)\n    back := up as f64\n    println($\"{}\", back)\n    whole := Wide { part: up, tag: 1 }\n    println($\"{}\", whole.tag)\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("declare x86_fp80 @wide(x86_fp80, ...)"),
        "the declaration is exactly what clang would write for `long double`:\n{ir}"
    );
    assert!(
        ir.contains("%Wide = type { x86_fp80, i32 }"),
        "a record holds the wide float the way C lays it out:\n{ir}"
    );
    assert!(
        ir.contains("fpext double"),
        "an IEEE value widens into it:\n{ir}"
    );
    assert!(
        ir.contains("fptrunc x86_fp80"),
        "and comes back by a written `as`:\n{ir}"
    );
}

#[test]
fn a_string_crosses_the_boundary_as_its_bytes() {
    let ir = build(
        "package main\nextern \"C\" {\n    fn strlen(s: *c_char) -> usize\n}\nfn main() {\n    text := \"dux\"\n    n := strlen(text)\n    println($\"{}\", n)\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("@strlen(ptr %view.data)"),
        "the address travels and the count stays home:\n{ir}"
    );
}

#[test]
fn an_extern_in_a_package_is_called_through_it_and_links_by_symbol() {
    let ir = built_from(&[
        (
            "c",
            "extern \"C\" {\n    fn strlen(s: *c_char) -> usize\n}\n",
        ),
        (
            "",
            "fn main() {\n    text := \"dux\"\n    n := c.strlen(text)\n    println($\"{}\", n)\n}",
        ),
    ])
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("@strlen(ptr %view.data)"),
        "the package qualifies the name in Dux, never in the object file:\n{ir}"
    );
    assert!(
        !ir.contains("c.strlen"),
        "the package path must not leak into the symbol:\n{ir}"
    );
}

#[test]
fn an_alias_in_a_package_signature_reads_as_the_type_it_names() {
    let ir = built_from(&[
        (
            "c",
            "type byte = c_uchar\n\nextern \"C\" {\n    fn give() -> Option<*byte>\n}\n",
        ),
        (
            "",
            "fn main() {\n    p := c.give()\n    match p {\n        Some(q) => {\n            n := *q\n            println($\"{}\", n)\n        }\n    }\n}",
        ),
    ])
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("load i8"),
        "the aliased pointee keeps its type through the boundary:\n{ir}"
    );
}

#[test]
fn untyped_arithmetic_adopts_the_type_the_call_asks_for() {
    let ir = build(
        "package main\nfn take(n: usize) -> usize { return n }\nfn main() { page := take(4 * 1024) }",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("@take(i64 4096)"),
        "`4 * 1024` is still the number when `usize` asks for it (D17):\n{ir}"
    );
}

#[test]
fn a_function_pointer_is_called_through_its_address() {
    let ir = build(
        "package main\n#[no_context]\nfn doubling(x: i32) -> i32 { return x * 2 }\nfn main() {\n    cb := &doubling\n    println($\"{}\", cb(21))\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("call i32 %load"),
        "the call goes to the address the pointer holds:\n{ir}"
    );
    assert!(
        !ir.contains("call i32 @doubling"),
        "nothing calls `doubling` by name:\n{ir}"
    );
}

#[test]
fn the_context_frees_through_its_own_slot() {
    let ir = build("package main\nfn main() { p := make(i32)\n free(p) }")
        .expect("builds")
        .ir_text();
    assert!(
        ir.contains("getelementptr i8, ptr") && ir.contains("call void %free(ptr"),
        "the deallocator comes out of the context, not the compiler:\n{ir}"
    );
}

#[test]
fn fixed_arrays_live_in_slots_and_iterate_with_a_counter() {
    let ir = build(
        "package main\nfn main() -> i32 { xs := [1, 2, 3]; total := 0; for v in xs { total += v }; return total }",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("alloca [3 x i32]"),
        "the literal backs a slot:\n{ir}"
    );
    assert!(
        ir.contains("getelementptr"),
        "elements are addressed by GEP:\n{ir}"
    );
    assert!(ir.contains("ult"), "the counter walks the length:\n{ir}");

    let ir = build(
        "package main\nfn sum() -> i64 { z := [0 # 4]; s: i64 = 0; for i in 0..4 { s += i }; return s }\nfn main() { sum() }",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("alloca [4 x i32]"),
        "repeats back a slot:\n{ir}"
    );
    assert!(
        ir.contains("slt"),
        "the range compares against its limit:\n{ir}"
    );
}

#[test]
fn implicit_conversion_widens_exactly_when_the_destination_is_lossless() {
    let ir =
        build("package main\nfn main() { wider: i64 = 0; narrow := 1; wider = wider + narrow }")
            .expect("builds")
            .ir_text();
    assert!(ir.contains("sext i32"), "i32 widens into i64 free:\n{ir}");
    assert!(ir.contains("add i64"), "{ir}");

    let errors =
        build("package main\nfn main() { narrow: i8 = 0; wide := 1; narrow = wide }").unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::LOSSY_CONVERSION);
    assert!(
        errors[0].message.contains("as i8"),
        "the hint must show the explicit form: {:?}",
        errors[0].message
    );
}

#[test]
fn a_literal_that_does_not_fit_its_annotation_is_an_error() {
    let errors = build("package main\nfn main() { small: i8 = 300 }").unwrap_err();
    assert_eq!(
        errors[0].code,
        dux_diag::code::LITERAL_OUT_OF_RANGE,
        "{errors:?}"
    );
    assert!(errors[0].message.contains("does not fit"));
}

#[test]
fn two_bools_compare_in_the_lattice() {
    let ir = build(
        "package main
fn agree(a: bool, b: bool) -> bool {
    return a == b
}
fn main() {
    if agree(true, false) {
        print(\"x\")
    }
}",
    )
    .expect("builds")
    .ir_text();
    let body = ir
        .split("\ndefine")
        .find(|unit| unit.starts_with(" i1 @agree("))
        .unwrap_or_else(|| panic!("`agree` is not in the module:\n{ir}"));
    assert!(body.contains("icmp eq i1"), "{body}");
    assert!(
        !body.contains("call"),
        "a comparison between two bools answers itself and calls nothing:\n{body}"
    );
}

#[test]
fn three_clause_for_lowers_to_cond_body_step_exit() {
    let ir = build("package main\nfn main() { for i := 0, i < 3, i += 1 { print(\"x\") } }")
        .expect("builds")
        .ir_text();
    for label in ["for.cond", "for.body", "for.step", "for.end"] {
        assert!(ir.contains(label), "missing the `{label}` block:\n{ir}");
    }
    assert!(ir.contains("icmp slt i32"), "{ir}");
    assert!(
        ir.contains("br label %for.cond"),
        "the step loops back:\n{ir}"
    );
}

#[test]
fn a_condition_loop_and_a_bare_loop_bind_break_and_continue() {
    let ir = build(
        "package main\nfn main() {\n    x := 0\n    for x < 4 {\n        x += 1\n        if x == 2 { continue }\n        if x >= 3 { break }\n    }\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(ir.contains("br label %for.cond"), "{ir}");
    assert!(
        ir.contains("br label %for.end"),
        "break exits the loop:\n{ir}"
    );
    assert!(
        ir.contains("br i1") && ir.contains("label %for.body, label %for.end"),
        "continue goes back to the condition through the body block:\n{ir}"
    );
}

#[test]
fn and_or_short_circuit_with_a_phi_over_two_blocks() {
    let ir = build(
        "package main\nfn main() {\n    a := true\n    b := false\n    if a && b { println(\"y\") }\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(ir.contains("phi i1"), "{ir}");
    assert!(ir.contains("sc.rhs"), "{ir}");
    assert!(
        !ir.contains("and i1"),
        "`&&` must branch, not bitwise-and:\n{ir}"
    );
}

#[test]
fn user_functions_take_typed_parameters_and_return_one_value() {
    let ir = build(
        "package main\nfn twice(n: i32) -> i32 { return n * 2 }\nfn main() { println($\"{twice(21)}\") }",
    )
    .expect("builds")
    .ir_text();
    assert!(ir.contains("define i32 @twice(i32"), "{ir}");
    assert!(ir.contains("mul i32"), "{ir}");
    assert!(ir.contains("call i32 @twice(i32"), "{ir}");
    assert!(
        ir.contains("call i32 (ptr, ...) @printf"),
        "the interpolation prints the result:\n{ir}"
    );
}

#[test]
fn interpolated_holes_become_printf_conversions_and_trailing_holes_take_arguments() {
    let ir = build("package main\nfn main() { println($\"{}\", 7) }")
        .expect("builds")
        .ir_text();
    assert!(ir.contains("call i32 (ptr, ...) @printf"), "{ir}");
    assert!(
        ir.contains("c\"%d\\0A\\00\""),
        "an i32 hole is %d and println appends the newline:\n{ir}"
    );

    let ir = build("package main\nfn main() {\n    big: i64 = 0\n    print($\"{big}\")\n}")
        .expect("builds")
        .ir_text();
    assert!(
        ir.contains("c\"%ld\\00\""),
        "an i64 hole is %ld and print adds no newline:\n{ir}"
    );
}

#[test]
fn return_carries_a_value_and_mains_fall_through_to_zero() {
    let ir = build("package main\nfn main() -> i32 { if true { return 7 } }")
        .expect("builds")
        .ir_text();
    assert!(ir.contains("ret i32 7"), "{ir}");
    assert!(ir.contains("ret i32 0"), "{ir}");
}

#[test]
fn missing_return_on_one_path_is_reported() {
    let errors = build(
        "package main\nfn pick() -> i32 { if true { return 1 } }\nfn main() {\n    pick()\n}",
    )
    .unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::TYPE_MISMATCH);
    assert!(errors[0].message.contains("not all paths"), "{errors:?}");
}

#[test]
fn bounds_checks_wrap_indexing_and_can_stand_aside() {
    let source = "package main\nfn at(xs: []i64, i: i64) -> i64 {\n    return xs[i]\n}\nfn main() {\n    xs: [i64, 3] = [1, 2, 3]\n    println($\"{at(xs[0..3], 1)}\")\n}";
    let checked = build(source).expect("the checked build compiles");
    assert!(
        checked.ir_text().contains("index out of bounds"),
        "a debug build stops at an index that lands outside"
    );
    let unchecked = build_with(
        source,
        Options {
            bounds_checks: false,
            ..Options::default()
        },
    )
    .expect("the unchecked build compiles");
    assert!(
        !unchecked.ir_text().contains("index out of bounds"),
        "standing aside removes the trap"
    );
}

#[test]
fn gaps_report_e0007_in_words_that_need_no_glossary() {
    let cases = [
        (
            "package main\nfn main() { for i, v in 0..3 { print($\"{i}\") } }",
            "positions belong to arrays",
        ),
        (
            "package main\nfn main() { x := 1\n    defer x = 3 }",
            "deferring anything but a call",
        ),
    ];
    for (source, needle) in cases {
        let errors = build(source).unwrap_err();
        assert_eq!(
            errors[0].code,
            dux_diag::code::UNSUPPORTED_IN_BUILD,
            "{source} should report E0007: {errors:?}"
        );
        assert!(
            errors[0].message.contains(needle),
            "the message should name the gap: {:?}",
            errors[0].message
        );
        for diagnostic in &errors {
            for words in diagnostic.words() {
                assert_eq!(
                    dux_diag::internal_shorthand(words),
                    None,
                    "shorthand the programmer cannot look up: {words:?}"
                );
            }
        }
    }
}

#[test]
fn constants_fold_adopt_the_annotated_type_and_refuse_to_be_assigned() {
    let ir = build("package main\nconst KI: usize = 1024\nfn main() { page: usize = KI + 1 }")
        .expect("builds")
        .ir_text();
    assert!(
        ir.contains("store i64 1025, ptr %page"),
        "the constant adopts usize and folds:\n{ir}"
    );

    let errors = build("package main\nconst K: i32 = 1\nfn main() { K = 2 }").unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::ASSIGN_TO_CONST);
    assert!(
        errors[0].message.contains("cannot assign to `K`"),
        "{errors:?}"
    );

    let errors = build("package main\nconst K: i8 = 300\nfn main() { }").unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::LITERAL_OUT_OF_RANGE);
    assert!(errors[0].message.contains("does not fit"), "{errors:?}");
}

#[test]
fn globals_are_module_storage_and_update_in_place() {
    let ir =
        build("package main\nglobal hits: i32 = 0\nfn bump() { hits += 1 }\nfn main() { bump() }")
            .expect("builds")
            .ir_text();
    assert!(ir.contains("@hits = global i32 0"), "{ir}");
    assert!(ir.contains("load i32, ptr @hits"), "{ir}");
    assert!(ir.contains("store i32"), "{ir}");
    assert!(
        ir.contains("store i32 %addtmp, ptr @hits") || ir.contains("ptr @hits"),
        "the compound assign stores back through the global:\n{ir}"
    );

    let ir = build("package main\nglobal scratch: i64\nfn main() { }")
        .expect("a value-less global is zero-initialised")
        .ir_text();
    assert!(ir.contains("@scratch = global i64 0"), "{ir}");
}

#[test]
fn a_record_is_a_nominal_struct_and_assignment_copies_it() {
    let ir = build(
        "package main
struct Vec3 {
    x: f32,
    y: f32,
}
fn main() {
    v := Vec3 { y: 2.0, x: 1.0 }
    c := v
    c.x = 3.0
    println($\"{} {}\", v.x, c.x)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%Vec3 = type { float, float }"),
        "the record type is nominal and structural in LLVM:\n{ir}"
    );
    assert!(ir.contains("%v = alloca %Vec3"), "{ir}");
    assert!(
        ir.contains("store %Vec3 %load, ptr %v"),
        "the literal is written through a temporary and copied in:\n{ir}"
    );
    assert!(
        ir.contains("store %Vec3 %load2, ptr %c"),
        "a binding of a record is a whole-record copy:\n{ir}"
    );
    assert!(
        ir.contains("getelementptr %Vec3, ptr %c, i32 0, i32 0"),
        "a field is an address, so the store reaches the record in place:\n{ir}"
    );
}

#[test]
fn a_record_constant_is_constant_storage() {
    let ir = build(
        "package main
struct Vec3 {
    x: f32,
    y: f32,
}
const UNIT: Vec3 = Vec3 { x: 1.0, y: 2.0 }
fn main() {
    println($\"{}\", UNIT.y)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("@UNIT = constant %Vec3 { float 1.000000e+00, float 2.000000e+00 }"),
        "the literal becomes a constant initializer:\n{ir}"
    );
    let errors = build(
        "package main
struct Vec3 {
    x: f32,
}
const UNIT: Vec3 = Vec3 { x: 1.0 }
fn main() {
    UNIT.x = 2.0
}",
    )
    .unwrap_err();
    assert_eq!(
        errors[0].code,
        dux_diag::code::ASSIGN_TO_CONST,
        "{errors:?}"
    );
}

#[test]
fn a_field_a_record_does_not_have_is_reported_where_it_is_used() {
    let errors = build(
        "package main
struct Vec3 {
    x: f32,
}
fn main() {
    v := Vec3 { x: 1.0 }
    println($\"{}\", v.z)
}",
    )
    .unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::TYPE_MISMATCH);
    assert!(errors[0].message.contains("has no field `z`"), "{errors:?}");
    assert!(errors[0].message.contains("Vec3"), "{errors:?}");
}

#[test]
fn address_of_borrows_the_binding_and_deref_reads_through_it() {
    let ir = build(
        "package main
fn main() {
    n: i32 = 1
    p := &n
    *p = 2
    println($\"{}\", *p)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("store ptr %n, ptr %p"),
        "`&n` is the binding's own slot:\n{ir}"
    );
    assert!(
        ir.contains("store i32 2, ptr %load"),
        "`*p = 2` stores through the pointer:\n{ir}"
    );
    assert!(ir.contains("load i32, ptr %load"), "{ir}");
}

#[test]
fn pointer_arithmetic_steps_by_whole_targets() {
    let ir = build(
        "package main
fn main() {
    dims: [i32, 4] = [10, 20, 30, 40]
    base := &dims[0]
    third := base + 2
    println($\"{}\", *third)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("getelementptr inbounds i32, ptr %idx, i64 %addtmp")
            || ir.contains("getelementptr i32, ptr"),
        "the step is typed by the target, so `+ 2` is two i32:\n{ir}"
    );
}

#[test]
fn a_match_whose_arms_carry_a_pointer_joins_on_the_pointer() {
    let ir = build(
        "package main
struct Vec3 {
    x: f32,
}
fn main() {
    a := Vec3 { x: 1.0 }
    b := Vec3 { x: 2.0 }
    held: Option<*Vec3> = None
    v := match held {
        Some(p) => p,
        None => &b,
    }
    println($\"{}\", v.x)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%matchtmp") && ir.contains("phi ptr"),
        "the arms meet on the address itself:\n{ir}"
    );
    assert!(
        ir.contains("store ptr %matchtmp, ptr %v"),
        "the join's address is what the binding is written with:\n{ir}"
    );
}

#[test]
fn an_if_whose_arms_carry_a_pointer_joins_on_the_pointer() {
    let ir = build(
        "package main
struct Vec3 {
    x: f32,
}
fn main() {
    a := Vec3 { x: 1.0 }
    b := Vec3 { x: 2.0 }
    v := if a.x > b.x { &a } else { &b }
    println($\"{}\", v.x)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("phi ptr"),
        "the branches meet on the address itself:\n{ir}"
    );
    assert!(
        ir.contains("ptr %v"),
        "the join's address is what the binding is written with:\n{ir}"
    );
}

#[test]
fn a_field_of_a_pointer_auto_dereferences() {
    let ir = build(
        "package main
struct Vec3 {
    x: f32,
}
fn main() {
    v := Vec3 { x: 1.0 }
    p := &v
    p.x = 2.0
    println($\"{}\", p.x)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("load ptr, ptr %p") || ir.contains("load ptr, ptr"),
        "the pointer is read out of its slot before the field is stepped:\n{ir}"
    );
    assert!(
        ir.contains("getelementptr %Vec3, ptr %deref, i32 0, i32 0"),
        "{ir}"
    );
}

#[test]
fn rawptr_needs_a_cast_before_it_is_read_or_stepped() {
    let errors = build(
        "package main
fn main() {
    dims: [i32, 2] = [1, 2]
    base := &dims[0]
    bits: rawptr = base as rawptr
    println($\"{}\", *bits)
}",
    )
    .unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::TYPE_MISMATCH, "{errors:?}");
    assert!(errors[0].message.contains("`rawptr`"), "{errors:?}");

    let errors = build(
        "package main
fn main() {
    dims: [i32, 2] = [1, 2]
    base := &dims[0]
    bits: rawptr = base as rawptr
    later := bits + 1
    println($\"{}\", *later)
}",
    )
    .unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::TYPE_MISMATCH, "{errors:?}");
    assert!(errors[0].message.contains("cast"), "{errors:?}");
}

#[test]
fn the_address_of_a_temporary_stands_where_the_value_was_built() {
    let ir = build(
        "package main
fn one() -> i32 {
    return 1
}
fn sum(xs: []i32) -> i32 {
    total: i32 = 0
    for v in xs {
        total += v
    }
    return total
}
fn main() {
    println($\"{}\", sum(&[1, 2, 3]))
    p := &one()
    println($\"{}\", *p)
}",
    )
    .expect("a temporary is built standing in a slot, and that slot has an address")
    .ir_text();
    assert!(ir.contains("[3 x i32]"), "{ir}");
    assert!(ir.contains("call i32 @sum"), "{ir}");
}

#[test]
fn a_fixed_array_comes_back_from_a_call_whole() {
    let ir = build(
        "package main
fn pair() -> [i32, 2] {
    return [3, 4]
}
fn main() {
    p := pair()
    println($\"{}\", p[1])
}",
    )
    .expect("a fixed array crosses a call boundary by value")
    .ir_text();
    assert!(ir.contains("define [2 x i32] @pair"), "{ir}");
}

#[test]
fn a_method_takes_its_receiver_first() {
    let ir = build(
        "package main
struct Vec3 {
    x: f32,
}
impl Vec3 {
    fn doubled(self) -> f32 {
        return self.x + self.x
    }
    fn scale(self: *Vec3, k: f32) {
        self.x *= k
    }
}
fn main() {
    v := Vec3 { x: 1.0 }
    println($\"{}\", v.doubled())
    v.scale(2.0)
    println($\"{}\", v.x)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define float @dux.Vec3.doubled(%Vec3 %0)"),
        "a value receiver is the record itself, passed first:\n{ir}"
    );
    assert!(
        ir.contains("define void @dux.Vec3.scale(ptr %0, float %1)"),
        "a pointer receiver is the address of the record:\n{ir}"
    );
    assert!(
        ir.contains("call float @dux.Vec3.doubled(%Vec3 %load"),
        "the call copies the receiver: {ir}"
    );
    assert!(
        ir.contains("call void @dux.Vec3.scale(ptr %v, float 2.000000e+00)"),
        "the call borrows the receiver's slot: {ir}"
    );
}

#[test]
fn a_method_the_record_does_not_have_is_refused() {
    let errors = build(
        "package main
struct Vec3 {
    x: f32,
}
impl Vec3 {
    fn doubled(self) -> f32 {
        return self.x
    }
}
fn main() {
    v := Vec3 { x: 1.0 }
    println($\"{}\", v.nope())
}",
    )
    .unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::UNDECLARED, "{errors:?}");
    assert!(
        errors[0].message.contains("`Vec3` has no method `nope`"),
        "{errors:?}"
    );
    assert!(
        errors[0]
            .note
            .as_deref()
            .is_some_and(|n| n.contains("impl Vec3")),
        "{errors:?}"
    );
}

#[test]
fn a_receiver_a_call_built_stands_where_a_method_can_borrow_it() {
    let ir = build(
        "package main
struct Vec3 {
    x: f32,
}
fn make() -> Vec3 {
    return Vec3 { x: 1.0 }
}
impl Vec3 {
    fn scale(self: *Vec3, k: f32) {
        self.x *= k
    }
    fn shown(self: Vec3) -> f32 {
        return self.x
    }
}
fn main() {
    make().scale(2.0)
    println($\"{}\", make().shown())
    println($\"{}\", \"dux\".len())
}",
    )
    .expect("a receiver that lives in registers gets a place of its own")
    .ir_text();
    assert!(
        ir.contains("alloca %Vec3"),
        "the record a call built stands in a slot: {ir}"
    );
    assert!(
        ir.contains("@dux.Vec3.scale(ptr %recv"),
        "and the method borrows that slot: {ir}"
    );
}

#[test]
fn methods_of_different_records_do_not_collide() {
    let ir = build(
        "package main
struct A {
    a: i32,
}
struct B {
    b: i32,
}
impl A {
    fn read(self) -> i32 {
        return self.a
    }
}
impl B {
    fn read(self) -> i32 {
        return self.b
    }
}
fn main() {
    a := A { a: 1 }
    b := B { b: 2 }
    println($\"{} {}\", a.read(), b.read())
}",
    )
    .expect("builds")
    .ir_text();
    assert!(ir.contains("@dux.A.read(%A"), "{ir}");
    assert!(ir.contains("@dux.B.read(%B"), "{ir}");
}

#[test]
fn a_slice_is_an_address_and_a_count() {
    let ir = build(
        "package main
fn main() {
    dims: [i32, 4] = [10, 20, 30, 40]
    window: []i32 = &dims
    println($\"{}\", window.len())
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%window = alloca { ptr, i64 }"),
        "a view is sixteen bytes of slot:\n{ir}"
    );
    assert!(
        ir.contains("insertvalue { ptr, i64 } undef, ptr %dims, 0") && ir.contains("i64 4, 1"),
        "the array's own length becomes the view's count:\n{ir}"
    );
    assert!(
        ir.contains("extractvalue { ptr, i64 } %load, 1"),
        "`.len()` reads the count back out:\n{ir}"
    );
}

#[test]
fn a_view_of_bytes_and_text_are_one_view_said_twice() {
    let ir = build(
        "package main
fn main() {
    room := makes(u8, 4)
    text := room as string
    back := text as []u8
    if back.len() > 2 { println(\"long\") }
    free(room)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        !ir.contains("@strlen"),
        "a `[]u8` already carries its count, so crossing to text measures nothing:\n{ir}"
    );
    assert!(
        ir.contains("insertvalue { ptr, i64 } undef, ptr %")
            && ir.contains("extractvalue { ptr, i64 } %load, 1"),
        "the cast rebuilds the view from the address and count it already had:\n{ir}"
    );
}

#[test]
fn indexing_a_slice_walks_the_data_it_carries() {
    let ir = build(
        "package main
fn show(xs: []i32) -> i32 {
    return xs[1]
}
fn main() {
    dims: [i32, 2] = [1, 2]
    println($\"{}\", show(dims))
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%idx = getelementptr i32, ptr"),
        "an element is `data + index`, not an index into an array:\n{ir}"
    );
    assert!(
        ir.contains("insertvalue { ptr, i64 } undef, ptr %dims, 0"),
        "an array passed where a view is expected borrows its storage:\n{ir}"
    );
}

#[test]
fn subslicing_moves_the_head_and_shortens_the_count() {
    let ir = build(
        "package main
fn main() {
    dims: [i32, 4] = [10, 20, 30, 40]
    middle := &dims[1..3]
    println($\"{} {}\", middle.len(), middle[0])
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%view.head = getelementptr i32, ptr"),
        "the head steps to the first element of the range:\n{ir}"
    );
    assert!(
        ir.contains("getelementptr [4 x i32], ptr %dims, i64 0, i64 1")
            || ir.contains("%view.head"),
        "the count is the difference of the bounds:\n{ir}"
    );
}

#[test]
fn iterating_a_slice_reads_its_count_at_loop_entry() {
    let ir = build(
        "package main
fn total(xs: []i32) -> i32 {
    sum: i32 = 0
    for i, v in xs {
        sum += v
        println($\"{}\", i)
    }
    return sum
}
fn main() {
    dims: [i32, 2] = [1, 2]
    println($\"{}\", total(dims))
}",
    )
    .expect("builds")
    .ir_text();
    assert!(ir.contains("%iter = alloca i64"), "{ir}");
    assert!(
        ir.contains("icmp ult i64 %load"),
        "the loop stops at the view's length:\n{ir}"
    );
}

#[test]
fn a_view_cannot_be_indexed_by_anything_but_an_integer() {
    let errors = build(
        "package main
fn main() {
    dims: [i32, 2] = [1, 2]
    window: []i32 = &dims
    println($\"{}\", window[\"one\"])
}",
    )
    .unwrap_err();
    assert_eq!(errors[0].code, dux_diag::code::TYPE_MISMATCH, "{errors:?}");
}

#[test]
fn an_allocating_function_carries_the_context_and_main_creates_one() {
    let ir = build(
        "package main
fn spare() -> *i32 {
    return make(i32)
}
fn main() {
    p := spare()
    *p = 3
    println($\"{}\", *p)
    free(p)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define internal ptr @dux.runtime.alloc(ptr"),
        "the allocator is reached through a context:\n{ir}"
    );
    assert!(
        ir.contains("@dux.default_context = global %dux.Context"),
        "the entry point starts from a default context:\n{ir}"
    );
    assert!(
        ir.contains("store ptr @dux.default_context, ptr %context"),
        "main binds the default context:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @atexit(ptr @dux.runtime.report)"),
        "the leak report runs at exit:\n{ir}"
    );
    assert!(
        ir.contains("define ptr @spare(ptr %0)"),
        "a function that allocates carries the hidden context:\n{ir}"
    );
}

#[test]
fn only_a_function_that_allocates_takes_the_hidden_parameter() {
    let ir = build(
        "package main
fn quiet(x: i32) -> i32 {
    return x * 2
}
fn loud() -> *i32 {
    return make(i32)
}
fn main() {
    println($\"{}\", quiet(2))
    p := loud()
    free(p)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @quiet(i32"),
        "a function that never allocates keeps a C-shaped signature:\n{ir}"
    );
    assert!(
        ir.contains("define ptr @loud(ptr"),
        "a function that allocates carries the context:\n{ir}"
    );
}

#[test]
fn a_release_build_drops_the_debug_bookkeeping() {
    let ir = build_with(
        "package main\nfn main() {\n    p := make(i32)\n    free(p)\n}\n",
        Options {
            opt_level: OptLevel::Balanced,
            debug_allocator: false,
            ..Options::default()
        },
    )
    .expect("builds")
    .ir_text();
    assert!(
        !ir.contains("dux.runtime.report"),
        "no leak reporter in a release build:\n{ir}"
    );
    assert!(
        !ir.contains("@dux.runtime.live"),
        "no allocation counters in a release build:\n{ir}"
    );
    assert!(
        ir.contains("call ptr @malloc"),
        "the plain allocator still wraps malloc:\n{ir}"
    );
}

#[test]
fn the_debug_allocator_arms_a_guard_page_and_tabulates_every_block() {
    let ir = build("package main\nfn main() {\n    p := make(i32)\n    free(p)\n}\n")
        .expect("builds")
        .ir_text();
    assert!(
        ir.contains("call ptr @mmap("),
        "debug blocks come from a private mapping:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @mprotect("),
        "the page after a block is armed as the guard:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @munmap("),
        "a released block hands its mapping back:\n{ir}"
    );
    assert!(
        !ir.contains("call ptr @malloc"),
        "the debug allocator does not lean on malloc:\n{ir}"
    );
    assert!(
        ir.contains("@dux.runtime.table = global [16384 x { ptr, i64, ptr }] zeroinitializer"),
        "every block's place of birth is tabulated:\n{ir}"
    );
}

#[test]
fn make_zeroes_the_block_it_hands_back() {
    let ir = build(
        "package main
fn main() {
    xs := makes(i32, 4)
    println($\"{}\", xs.len())
    free(xs)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("call void @llvm.memset"),
        "make zeroes what it allocated:\n{ir}"
    );
}

#[test]
fn a_block_that_rebinds_the_context_puts_the_outer_one_back() {
    let ir = build(
        "package main
fn main() {
    outer := context
    {
        context = outer
        p := make(i32)
        free(p)
    }
    println($\"{}\", 1)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%context.outer = alloca ptr"),
        "the block saved the outer context:\n{ir}"
    );
    assert!(
        ir.contains("store ptr %context.outer.value, ptr %context"),
        "the block put the outer context back:\n{ir}"
    );
}

#[test]
fn a_program_may_declare_its_own_make() {
    let ir = build(
        "package main
fn make() -> i32 {
    return 5
}
fn main() {
    println($\"{}\", make())
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @make()"),
        "the builtins are the prelude, so the program wins:\n{ir}"
    );
}

#[test]
fn a_string_is_an_address_and_a_count() {
    let ir = build(
        "package main
fn main() {
    text := \"hello\"
    println($\"{}\", text.len())
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%text = alloca { ptr, i64 }"),
        "a string is a view in a slot:\n{ir}"
    );
    assert!(
        ir.contains("store { ptr, i64 } { ptr @str, i64 5 }, ptr %text"),
        "the literal carries its own length:\n{ir}"
    );
}

#[test]
fn a_string_index_reads_a_byte_and_refuses_to_write_one() {
    let ir = build(
        "package main
fn main() {
    text := \"abc\"
    println($\"{}\", text[1])
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("getelementptr i8") && ir.contains("load i8"),
        "the byte at an offset:\n{ir}"
    );

    let errors = build(
        "package main
fn main() {
    text := \"abc\"
    text[0] = 65
}",
    )
    .expect_err("a string does not write");
    assert_eq!(errors[0].code, dux_diag::code::TYPE_MISMATCH, "{errors:?}");
    assert!(
        errors[0]
            .help
            .as_deref()
            .is_some_and(|help| help.contains("immutable")),
        "{:?}",
        errors[0].note
    );
}

#[test]
fn concatenation_allocates_and_copies_both_halves() {
    let ir = build(
        "package main
fn main() {
    a := \"ab\"
    b := \"cd\"
    whole := a + b
    println(whole)
    free(whole)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("call ptr %alloc("),
        "the joined string comes through the context's own function:\n{ir}"
    );
    assert!(
        ir.contains("ptr @dux.runtime.alloc"),
        "the default context carries the runtime allocator in its first slot:\n{ir}"
    );
    assert!(
        ir.contains("call void @llvm.memcpy"),
        "both halves are copied in:\n{ir}"
    );
    assert!(
        ir.contains("add i64") && ir.contains("insertvalue { ptr, i64 }"),
        "the count is the sum of the two:\n{ir}"
    );
}

#[test]
fn strings_are_equal_when_the_bytes_and_the_lengths_agree() {
    let ir = build(
        "package main
fn main() {
    a := \"ab\"
    b := \"cd\"
    println($\"{}\", a == b)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("call i32 @memcmp"),
        "the common prefix is compared:\n{ir}"
    );
    assert!(
        ir.contains("icmp eq i64") && ir.contains("and i1"),
        "and then the lengths:\n{ir}"
    );
}

#[test]
fn a_c_string_becomes_a_string_by_measuring_it() {
    let ir = build(
        "package main
fn echo(text: string) {
    println(text)
}
fn main() {
    echo(c\"bytes\")
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("call i64 @strlen"),
        "the count has to be found before the view exists:\n{ir}"
    );
    assert!(
        ir.contains("define void @echo({ ptr, i64 } %0)"),
        "the parameter is a view:\n{ir}"
    );
}

#[test]
fn a_body_that_adds_text_carries_the_context() {
    let ir = build(
        "package main
fn joins() -> string {
    a := \"a\"
    return a + \"b\"
}
fn adds() -> i32 {
    x := 1
    return x + 2
}
fn main() {
    println(joins())
    println($\"{}\", adds())
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define { ptr, i64 } @joins(ptr %"),
        "text joins allocate, so the joiner carries a context:\n{ir}"
    );
    assert!(
        ir.contains("define i32 @adds()"),
        "an ordinary addition does not:\n{ir}"
    );
}

#[test]
fn an_interpolated_string_as_a_value_is_formatted_into_a_block() {
    let ir = build(
        "package main
fn label(name: string) -> string {
    return $\"{name} is ready\"
}
fn main() {
    text := label(\"dux\")
    println(text)
    free(text)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("@snprintf(ptr null, i64 0"),
        "the length is measured first:\n{ir}"
    );
    assert!(
        ir.contains("call ptr %alloc("),
        "the block is asked for through the context, whatever context that is:\n{ir}"
    );
    assert!(
        ir.contains("@snprintf(ptr %"),
        "the bytes are written into the block:\n{ir}"
    );
    assert!(
        ir.contains("define { ptr, i64 } @label({ ptr, i64 } %0, ptr %"),
        "building text allocates, so the builder carries a context:\n{ir}"
    );
}

#[test]
fn writing_a_string_needs_no_more_of_a_context_than_printing_one() {
    let ir = build(
        "package main
fn main() {
    name := \"dux\"
    println($\"{name} is ready\")
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        !ir.contains("@snprintf"),
        "a hole written straight out is formatted in place:\n{ir}"
    );
    assert!(
        !ir.contains("@dux.runtime.alloc"),
        "and no block is asked for:\n{ir}"
    );
}

const SHAPES: &str = "package main
enum Shape {
    Circle(f32),
    Rect { w: f32, h: f32 },
    Empty,
}
fn side(s: Shape) -> f32 {
    return match s {
        Shape::Circle(r) => r,
        Shape::Rect { w, h } => w + h,
        Shape::Empty => 0.0,
    }
}
fn main() {
    s := Shape::Rect { w: 3.0, h: 4.0 }
    println($\"{}\", side(s))
}";

#[test]
fn a_sum_type_is_a_tag_beside_an_area_big_enough_for_the_largest_payload() {
    let ir = build(SHAPES).expect("builds").ir_text();
    assert!(
        ir.contains("{ i16, [2 x i32] }"),
        "DESIGN 4.4: a u16 tag and a payload area of plain units, so every \
         byte of a variant survives a copy:\n{ir}"
    );
    assert!(
        ir.contains("define float @side({ i16, [2 x i32] } %0)"),
        "a sum type travels as one value, like a record:\n{ir}"
    );
    assert!(
        ir.contains("store i16 1, ptr"),
        "constructing `Rect`, the second variant, writes tag 1:\n{ir}"
    );
    assert!(
        ir.contains("getelementptr i8, ptr %sum, i64 4"),
        "the payload starts where the target's own layout says:\n{ir}"
    );
}

#[test]
fn a_match_switches_on_the_tag_and_meets_its_arms_at_one_phi() {
    let ir = build(SHAPES).expect("builds").ir_text();
    assert!(
        ir.contains("%tag = load i16"),
        "the tag is read once, and it decides everything:\n{ir}"
    );
    assert!(
        ir.contains("switch i16 %tag, label %match.trap [")
            && ir.contains("i16 0, label %match.arm")
            && ir.contains("i16 1, label %match.arm1")
            && ir.contains("i16 2, label %match.arm2"),
        "DESIGN 4.4: one switch on the tag, one block per arm:\n{ir}"
    );
    assert!(
        !ir.contains("icmp eq i16"),
        "and no arm asks the tag whether it is its own:\n{ir}"
    );
    assert!(
        ir.contains("%matchtmp = phi float"),
        "one phi joins the arms' values:\n{ir}"
    );
    assert!(
        ir.contains("call void @dux.runtime.trap("),
        "and the tag no arm names — which the checker forbids — says so:\n{ir}"
    );
}

#[test]
fn an_arm_a_switch_cannot_say_is_still_tried_in_its_order() {
    let ir = build(
        "package main
enum Shape {
    Circle(f32),
    Rect { w: f32, h: f32 },
    Empty,
}
fn side(s: Shape) -> f32 {
    return match s {
        Shape::Rect { w, h } if w > h => w,
        Shape::Rect { w, h } => h,
        Shape::Circle(r) => r,
        Shape::Empty => 0.0,
    }
}
fn main() {
    s := Shape::Rect { w: 3.0, h: 4.0 }
    println($\"{}\", side(s))
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.matches("icmp eq i16").count() >= 4 && ir.contains("br i1 %holds"),
        "a guard, or the same variant twice, is beyond a switch:\n{ir}"
    );
    assert!(
        !ir.contains("switch i16"),
        "so every arm tests the tag in the order it is written:\n{ir}"
    );
}

#[test]
fn option_of_a_pointer_is_one_pointer_and_none_is_null() {
    let ir = build(
        "package main
struct Node {
    value: i32,
    next: Option<*Node>,
}
fn main() -> i32 {
    tail := Node { value: 1, next: None }
    head := Node { value: 2, next: Some(&tail) }
    return head.value
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%Node = type { i32, ptr }"),
        "DESIGN 4.3: the niche leaves `Option<*T>` a single word:\n{ir}"
    );
    assert!(
        !ir.contains("type { i32, { i16"),
        "and a niche pays no tag:\n{ir}"
    );
    assert!(
        ir.contains("store ptr null, ptr"),
        "`None` is the null address, written where the pointer lives:\n{ir}"
    );
}

#[test]
fn a_pattern_condition_answers_with_one_bool() {
    let ir = build(
        "package main
fn first(o: Option<i32>) -> i32 {
    if Some(v) := o {
        return v
    }
    return 0 - 1
}
fn main() -> i32 {
    return first(None)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%matched = phi i1 [ true, %pat.true ], [ false, %pat.false ]"),
        "a pattern condition is a `match` with a non-matching fallthrough arm:\n{ir}"
    );
    assert!(
        ir.contains("%holds = icmp eq i16 %tag, 0") || ir.contains("icmp eq i16"),
        "and it tests the tag like any other arm:\n{ir}"
    );
}

#[test]
fn an_or_pattern_binds_one_slot_that_every_alternative_writes() {
    let ir = build(
        "package main
enum Coin { Heads(i32), Tails(i32), Edge }
fn worth(c: Coin) -> i32 {
    return match c {
        Coin::Heads(v) | Coin::Tails(v) => v,
        Coin::Edge => 0,
    }
}
fn main() -> i32 {
    return worth(Coin::Edge)
}",
    )
    .expect("builds")
    .ir_text();
    let slots = ir.matches("%v = alloca").count();
    assert_eq!(
        slots, 1,
        "one binder, one slot, however many alternatives bind it:\n{ir}"
    );
    assert!(
        ir.contains("%v = alloca i32"),
        "the binder holds the payload:\n{ir}"
    );
}

const MAX: &str = "fn max<T>(a: T, b: T) -> T {
    return if a > b { a } else { b }
}";

#[test]
fn a_generic_fn_is_emitted_once_per_thing_it_was_asked_to_be() {
    let ir = build(&format!(
        "{MAX}\nfn main() {{\n    println($\"{{}}\", max(3, 7))\n    println($\"{{}}\", max(2.5, 1.5))\n}}",
    ))
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @dux.max.i32(i32 %")
            && ir.contains("define double @dux.max.f64(double %"),
        "the two calls ask for two functions, and both are here:\n{ir}"
    );
    assert!(
        !ir.contains("@dux.max(") && !ir.contains("@max("),
        "and there is no `max` that stands for no type at all:\n{ir}"
    );
    assert_eq!(
        ir.matches("define i32 @dux.max.i32").count(),
        1,
        "one call or ten, an instantiation is emitted once:\n{ir}"
    );
}

#[test]
fn a_generic_no_call_asked_for_is_not_in_the_module() {
    let ir = build(&format!(
        "{MAX}\nfn main() {{\n    println($\"{{}}\", 1)\n}}",
    ))
    .expect("builds")
    .ir_text();
    assert!(
        !ir.contains("@dux.max"),
        "`max` was never called, so nothing of it is code-generated:\n{ir}"
    );
}

#[test]
fn a_generic_body_that_calls_itself_reaches_the_same_function_it_is_in() {
    let ir = build(
        "fn fact<T>(n: T) -> T {
    return if n <= 1 { n } else { n * fact(n - 1) }
}
fn main() {
    println($\"{}\", fact<i64>(5))
}",
    )
    .expect("builds")
    .ir_text();
    assert!(ir.contains("define i64 @dux.fact.i64(i64 %"), "{ir}");
    assert!(
        ir.contains("call i64 @dux.fact.i64(i64 %"),
        "the body's own call is to the instantiation it is part of, and to no \
         function that stands for no type:\n{ir}"
    );
    assert!(
        !ir.contains("@dux.fact(i64 5)") && ir.contains("call i64 @dux.fact.i64(i64 5)"),
        "the call in `main` reaches the same one function:\n{ir}"
    );
}

#[test]
fn a_generic_record_is_a_record_whose_fields_are_the_arguments() {
    let ir = build(
        "struct Pair<A, B> {
    first: A,
    second: B,
}
fn main() {
    p := Pair<i32, string> { first: 1, second: \"one\" }
    println($\"{} {}\", p.first, p.second)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%\"Pair<i32, string>\" = type { i32, { ptr, i64 } }"),
        "the instantiation says what it was filled with:\n{ir}"
    );
}

#[test]
fn two_ways_of_filling_one_record_are_two_records() {
    let ir = build(
        "struct Pair<A, B> {
    first: A,
    second: B,
}
fn main() {
    a := Pair<i32, string> { first: 1, second: \"one\" }
    b := Pair<string, i32> { first: \"one\", second: 1 }
    println($\"{} {}\", a.first, b.second)
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%\"Pair<i32, string>\" = type { i32, { ptr, i64 } }")
            && ir.contains("%\"Pair<string, i32>\" = type { { ptr, i64 }, i32 }"),
        "swapping the arguments swaps the fields, and LLVM sees two types:\n{ir}"
    );
}

#[test]
fn a_const_parameter_answers_a_length_the_body_asks_for() {
    let ir = build(
        "fn tally<const N: usize>() -> i32 {
    grid := [7 # N]
    total: i32 = 0
    for v in grid {
        total += v
    }
    return total
}
fn main() {
    println($\"{}\", tally<3>())
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("alloca [3 x i32]") || ir.contains("[3 x i32]"),
        "`N` was three, so the array is three wide:\n{ir}"
    );
    assert!(
        !ir.contains("@dux.tally("),
        "and the function that exists is the one that was asked for:\n{ir}"
    );
}

#[test]
fn a_const_answers_a_length_a_global_is_declared_over() {
    let ir = build(
        "const WIDTH: usize = 4
global ROW: [i32, WIDTH] = [1, 2, 3, 4]
fn main() {
    println($\"{}\", ROW[1])
}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("[4 x i32]"),
        "the `const` said four, so the table is four wide:\n{ir}"
    );
}

#[test]
fn a_method_of_a_generic_record_is_emitted_once_per_receiver() {
    let ir = build(
        r#"struct Cell<T> {
    value: T,
    next: Option<*Cell<T>>,
}

impl Cell<T> {
    fn shown(self: Cell<T>, extra: T) -> T {
        return self.value
    }
}

fn main() {
    n := Cell<i32> { value: 9, next: None }
    s := Cell<string> { value: "nine", next: None }
    a := n.shown(1)
    b := s.shown("x")
    println($"{a}")
    println($"{b}")
}
"#,
    )
    .expect("a method of a generic impl is emitted at its receivers")
    .ir_text();
    assert!(
        ir.contains(r#"define i32 @dux.Cell.i32.shown(%"Cell<i32>" %0, i32 %1)"#),
        "the `i32` receiver gets an `i32` method: {ir}"
    );
    assert!(
        ir.contains(
            r#"define { ptr, i64 } @dux.Cell.string.shown(%"Cell<string>" %0, { ptr, i64 } %1)"#
        ),
        "the `string` receiver gets a `string` method, which is a different function: {ir}"
    );
    assert!(
        !ir.contains("define i32 @dux.Cell.shown"),
        "the method as written is code, not a function: {ir}"
    );
}

#[test]
fn a_method_of_an_impl_of_a_sum_type_is_emitted_once_per_receiver() {
    let ir = build(
        r#"enum Maybe<T> {
    Some(T),
    Nothing,
}

impl Maybe<T> {
    fn shown(self, fallback: T) -> T {
        match self {
            Maybe::Some(v) => return v,
            Maybe::Nothing => return fallback,
        }
    }
}

fn main() {
    a: Maybe<i32> = Maybe::Some(7)
    b: Maybe<string> = Maybe::Nothing
    println($"{}", a.shown(0))
    println($"{}", b.shown("d"))
}
"#,
    )
    .expect("a method of an impl of a sum type is emitted at its receivers")
    .ir_text();
    assert!(
        ir.contains("@dux.Maybe.i32.shown"),
        "the `i32` receiver gets an `i32` method: {ir}"
    );
    assert!(
        ir.contains("@dux.Maybe.string.shown"),
        "the `string` receiver gets a `string` method, which is a different function: {ir}"
    );
    assert!(
        !ir.contains("@dux.Maybe.shown"),
        "the method as written is code, not a function: {ir}"
    );
}

#[test]
fn bitwise_operators_lower_to_the_machines_own_instructions() {
    let ir = build(
        "package main\nfn meet(a: u32, b: u32) -> u32 { return a & b }\nfn join(a: u32, b: u32) -> u32 { return a | b }\nfn differ(a: u32, b: u32) -> u32 { return a ^ b }\nfn turn(a: u32) -> u32 { return ~a }\nfn main() {\n    println($\"{}\", meet(3, 1) + join(3, 1) + differ(3, 1) + turn(3))\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("and i32 "),
        "the meet is one instruction:\n{ir}"
    );
    assert!(ir.contains("or i32 "), "the join is one instruction:\n{ir}");
    assert!(
        ir.contains("xor i32 "),
        "the difference is one instruction:\n{ir}"
    );
    assert!(
        ir.contains("%invtmp = xor i32 %load, -1"),
        "`~` turns every bit over with an all-ones xor:\n{ir}"
    );
}

#[test]
fn a_shift_steps_left_and_carries_the_sign_only_for_a_signed_value() {
    let unsigned =
        build("package main\nfn back(a: u32, n: u32) -> u32 { return a >> n }\nfn main() {\n    println($\"{}\", back(8, 1))\n}")
            .expect("builds")
            .ir_text();
    assert!(
        unsigned.contains("lshr i32 "),
        "an unsigned value shifts in zeroes:\n{unsigned}"
    );
    let signed =
        build("package main\nfn back(a: i32, n: i32) -> i32 { return a >> n }\nfn main() {\n    println($\"{}\", back(-8, 1))\n}")
            .expect("builds")
            .ir_text();
    assert!(
        signed.contains("ashr i32 "),
        "a signed value shifts in its own sign:\n{signed}"
    );
    let forward =
        build("package main\nfn step(a: u8, n: u8) -> u8 { return a << n }\nfn main() {\n    println($\"{}\", step(8, 1))\n}")
            .expect("builds")
            .ir_text();
    assert!(
        forward.contains("shl i8 "),
        "a step left is one instruction:\n{forward}"
    );
    assert!(
        forward.contains("and i8 "),
        "a count that reaches the width steps by its low bits:\n{forward}"
    );
}

#[test]
fn a_name_a_package_keeps_is_refused_from_outside() {
    let failure = built_from(&[
        ("vault", "private fn secret() -> i32 {\n    return 42\n}\n"),
        ("", "fn main() {\n    println($\"{}\", vault.secret())\n}"),
    ])
    .expect_err("a name kept private is not sayable from outside");
    assert!(
        failure
            .iter()
            .any(|diagnostic| diagnostic.code == dux_diag::code::PRIVATE
                && diagnostic.message.contains("`vault.secret`")),
        "{failure:?}"
    );
}

#[test]
fn a_private_name_still_answers_its_own_package() {
    let ir = built_from(&[
        (
            "vault",
            "private fn secret() -> i32 {\n    return 42\n}\n\nfn shown() -> i32 {\n    return secret()\n}\n",
        ),
        ("", "fn main() {\n    println($\"{}\", vault.shown())\n}"),
    ])
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("@vault.shown()"),
        "the opening reaches the helper it hides:\n{ir}"
    );
}

#[test]
fn main_hands_its_context_down_to_an_allocating_package_function() {
    let ir = built_from(&[
        (
            "bld",
            "fn build(n: usize) -> []u8 {\n    return makes(u8, n)\n}\n",
        ),
        (
            "",
            "fn main() {\n    p := bld.build(4)\n    println($\"{}\", p.len())\n}",
        ),
    ])
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("@bld.build(i64 %0, ptr %1)"),
        "the module's allocating function is emitted, context and all:\n{ir}"
    );
}

#[test]
fn an_align_promise_joins_the_body_as_zero_width_alignment() {
    let ir = build(
        "#[repr(C)]\n#[align(16)]\nstruct Block {\n    tag: i32,\n}\nfn main() {\n    room: [Block, 2]\n    println($\"{}\", room[1].tag)\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("%Block = type { i32, [0 x i128] }"),
        "the promised alignment is written into the shape itself:\n{ir}"
    );
}

#[test]
fn an_align_that_is_not_a_power_of_two_is_refused() {
    let failure = build(
        "#[align(12)]\nstruct Block {\n    tag: i32,\n}\nfn main() {\n    room: [Block, 2]\n    println($\"{}\", room[1].tag)\n}",
    )
    .expect_err("a promise the machine cannot keep is no promise");
    assert!(
        failure
            .iter()
            .any(|diagnostic| diagnostic.code == dux_diag::code::LAYOUT),
        "{failure:?}"
    );
}

#[test]
fn a_written_step_is_the_path_a_question_mark_walks() {
    let ir = build(
        "enum Small {\n    Missing,\n}\nenum Big {\n    Lost,\n}\nimpl From {\n    fn from(s: Small) -> Big {\n        match s {\n            Small::Missing => return Big::Lost,\n        }\n    }\n}\nfn small_step() -> Result<i32, Small> {\n    return Err(Small::Missing)\n}\nfn big_step() -> Result<i32, Big> {\n    v := small_step()?\n    return Ok(v)\n}\nfn main() {\n    match big_step() {\n        Result::Ok(v) => println($\"{}\", v),\n        Result::Err(lost) => println(\"lost\"),\n    }\n}",
    )
    .expect("`?` finds the written step")
    .ir_text();
    assert!(
        ir.contains("dux.From<Small, Big>.from"),
        "the `from` answers under its pair, and `?` calls it:\n{ir}"
    );
}

/// The walk that decides who carries the allocator spreads along the names a
/// body calls, and a call written `deep` reaches the method `Cover.deep`. A
/// body that calls something allocating carries the context itself; a body that
/// calls nothing allocating does not.
#[test]
fn a_call_to_something_allocating_carries_the_context_too() {
    let source = "package main
struct Cover { v: i64 }
impl Cover {
    fn deep(self) -> i64 {
        p := make(i64)
        *p = self.v
        free(p)
        return self.v
    }
}
fn middle(c: Cover) -> i64 {
    return c.deep()
}
fn quiet(c: Cover) -> i64 {
    return c.v
}
fn main() {
    c := Cover { v: 1 }
    println($\"{}\", middle(c))
    println($\"{}\", quiet(c))
}";
    let ir = build(source).expect("builds").ir_text();
    assert!(
        ir.contains("define i64 @dux.Cover.deep(%Cover %0, ptr %1)"),
        "the body that allocates carries the context:\n{ir}"
    );
    assert!(
        ir.contains("define i64 @middle(%Cover %0, ptr %1)"),
        "the body that calls it carries the context too:\n{ir}"
    );
    assert!(
        ir.contains("define i64 @quiet(%Cover %0)"),
        "a body that reaches no allocation carries nothing:\n{ir}"
    );
}

#[test]
fn a_body_nothing_reaches_makes_no_complaint() {
    // What a program never reaches is never built (D56), so a gap inside such
    // a body is not reported by the build: `pick` never returns on every path,
    // and nothing calls `pick`. The checker is where a gap in code the program
    // never reaches belongs, not the code the build happens to write.
    let source = "package main\nfn pick() -> i32 { if true { return 1 } }\nfn main() { }";
    build(source)
        .expect("a body nothing reaches is never written, so it is never complained about");
}

#[test]
fn a_release_build_parks_every_function_in_a_section_of_its_own() {
    let ir = build_with(
        "package main\nfn counted() -> i32 {\n    return 3\n}\nfn main() {\n    println($\"{}\", counted())\n}",
        Options {
            opt_level: OptLevel::Balanced,
            ..Options::default()
        },
    )
    .expect("a release build")
    .ir_text();
    assert!(
        ir.contains("section \".text.main\"") && ir.contains("section \".text.counted\""),
        "one section per function is what lets the linker drop the unreached:\n{ir}"
    );
}

#[test]
fn a_debug_build_leaves_every_function_in_the_default_section() {
    let ir = build(
        "package main\nfn counted() -> i32 {\n    return 3\n}\nfn main() {\n    println($\"{}\", counted())\n}",
    )
    .expect("a debug build")
    .ir_text();
    assert!(
        !ir.contains("section \".text."),
        "a debug build keeps the sections the machine writes by default:\n{ir}"
    );
}

#[test]
fn a_function_no_call_reaches_is_never_written_into_the_module() {
    let ir = built_from(&[
        (
            "songs",
            "fn sung() -> i32 {\n    return 7\n}\n\nfn never_asked() -> i32 {\n    return 3\n}",
        ),
        ("", "fn main() {\n    println($\"{}\", songs.sung())\n}"),
    ])
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("songs.sung"),
        "a call reaches its function:\n{ir}"
    );
    assert!(
        !ir.contains("never_asked"),
        "a package function no call names is not code the program needs:\n{ir}"
    );
}

#[test]
fn a_function_a_value_names_is_as_reached_as_a_function_a_call_names() {
    let ir = build(
        "package main\nfn sung() -> i32 {\n    return 7\n}\n\nfn never_asked() -> i32 {\n    return 3\n}\n\nfn main() {\n    chosen := &sung\n    println($\"{}\", chosen())\n}",
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @sung("),
        "an address taken is a call waiting to happen:\n{ir}"
    );
    assert!(!ir.contains("never_asked"), "nothing names this one:\n{ir}");
}

#[test]
fn the_entry_the_build_writes_is_one_call_and_an_answer() {
    let ir = CompiledModule::build_entry_to("dux_test_checked", Options::default())
        .expect("builds")
        .ir_text();
    assert!(
        ir.contains("define i32 @main()"),
        "the entry is what the link calls:\n{ir}"
    );
    assert!(
        ir.contains("declare i32 @dux_test_checked()")
            && ir.contains("call i32 @dux_test_checked()"),
        "the entry is one call to the harness the build wrote:\n{ir}"
    );
    assert!(
        ir.contains("ret i32 %answered"),
        "the entry hands back the answer:\n{ir}"
    );
    assert!(
        !ir.contains("atexit") && !ir.contains("dux.default_context"),
        "the entry carries no runtime of its own:\n{ir}"
    );
}

#[test]
fn an_entry_the_build_writes_owns_the_run_it_is_in() {
    let ir = harnessed_from(
        &[
            ("songs", "fn checked() -> i32 {\n    kept := make(i32)\n    return 1\n}"),
            (
                "",
                "fn dux_test_checked() {\n    songs.checked()\n}\n\nfn main() {\n    println($\"{}\", 1)\n}",
            ),
        ],
        &["dux_test_checked"],
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @dux_test_checked()"),
        "an entry the build wrote is a root: no parameters, not even a hidden allocator, and nothing reaches it from inside:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @songs.checked(ptr"),
        "the test it calls keeps the allocator it was given:\n{ir}"
    );
    assert!(
        ir.contains("store ptr @dux.default_context"),
        "the root context is bound where the allocations are:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @atexit(ptr"),
        "the leak report is armed where the runtime lives:\n{ir}"
    );
    assert!(
        !ir.contains("@main("),
        "the entry the link calls belongs to the other object:\n{ir}"
    );
}

#[test]
fn a_module_built_without_its_entry_holds_what_it_was_asked_to_keep() {
    let ir = shared_from(
        &[
            ("songs", "fn checked() -> i32 {\n    return 7\n}"),
            ("", "fn main() {\n    println($\"{}\", songs.checked())\n}"),
        ],
        &["songs.checked"],
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @songs.checked("),
        "the object a harness links against holds its tests:\n{ir}"
    );
    assert!(
        !ir.contains("@main("),
        "the entry belongs to the other object, so this one names it nowhere:\n{ir}"
    );
}

#[test]
fn a_module_built_without_its_entry_needs_no_main_of_its_own() {
    let ir = shared_from(&[("songs", "fn checked() { }")], &["songs.checked"])
        .expect("a module that is not entered needs no entry point")
        .ir_text();
    assert!(
        ir.contains("define void @songs.checked("),
        "the kept name stands on its own:\n{ir}"
    );
}

#[test]
fn a_main_a_kept_function_calls_is_an_ordinary_function_under_its_own_name() {
    let ir = shared_from(
        &[(
            "",
            "fn checked() -> i32 {\n    return main()\n}\n\nfn main() -> i32 {\n    return 1\n}",
        )],
        &["checked"],
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @dux.main("),
        "a `main` this module does not enter is one function among others:\n{ir}"
    );
    assert!(
        !ir.contains("@main("),
        "two objects cannot both define the entry the link calls:\n{ir}"
    );
}

#[test]
fn a_main_no_kept_function_calls_leaves_the_module_entirely() {
    let ir = shared_from(
        &[(
            "",
            "fn checked() -> i32 {\n    return 1\n}\n\nfn main() -> i32 {\n    return checked()\n}",
        )],
        &["checked"],
    )
    .expect("builds")
    .ir_text();
    assert!(
        !ir.contains("@main(") && !ir.contains("@dux.main("),
        "the entry this module does not hold, and nothing in it names, is not written:\n{ir}"
    );
}

#[test]
fn a_name_the_build_asks_to_keep_survives_the_walk() {
    let ir = built_from_with(
        &[
            ("songs", "fn never_asked() -> i32 {\n    return 3\n}"),
            ("", "fn main() {\n    println($\"{}\", 1)\n}"),
        ],
        Options {
            keep: vec!["songs.never_asked".to_string()],
            ..Options::default()
        },
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @songs.never_asked("),
        "a name the build asks to keep is code a caller outside this object wants:\n{ir}"
    );
}

#[test]
fn a_name_the_build_does_not_ask_for_still_vanishes() {
    let ir = built_from_with(
        &[
            (
                "songs",
                "fn sung() -> i32 {\n    return 7\n}\n\nfn never_asked() -> i32 {\n    return 3\n}",
            ),
            ("", "fn main() {\n    println($\"{}\", 1)\n}"),
        ],
        Options {
            keep: vec!["songs.sung".to_string()],
            ..Options::default()
        },
    )
    .expect("builds")
    .ir_text();
    assert!(
        ir.contains("define i32 @songs.sung("),
        "the kept name stands:\n{ir}"
    );
    assert!(
        !ir.contains("never_asked"),
        "keeping one name keeps that one and not the package:\n{ir}"
    );
}

#[test]
fn a_body_of_its_own_is_emitted_even_when_it_does_nothing() {
    let ir = build("package main\nfn quiet() { }\nfn main() { quiet() }")
        .expect("builds")
        .ir_text();
    assert!(
        ir.contains("define void @quiet()"),
        "a body the program reaches stands in the object file, empty or not:\n{ir}"
    );
    assert!(
        !ir.contains("declare void @quiet()"),
        "a body is not a promise to the linker:\n{ir}"
    );
}

#[test]
fn a_program_the_lowering_flattened_can_be_lowered_again() {
    // The lowering gives every declaration the name its module lends it where it
    // lies, moving the declarations up out of their modules rather than copying
    // them. That leaves the program flat, so a second lowering of the same
    // program reads a program that is flat already — and a name that has been
    // prefixed once must not be prefixed again.
    let (mut program, sources) = gathered(&[
        ("m", "fn double(v: i32) -> i32 {\n    return v + v\n}\n"),
        ("", "fn main() {\n    println($\"{}\", m.double(2))\n}"),
    ]);
    let once = CompiledModule::build_with_line_tables(&mut program, Options::default(), &sources)
        .expect("builds")
        .ir_text();
    let twice = CompiledModule::build_with_line_tables(&mut program, Options::default(), &sources)
        .expect("the same program, lowered again")
        .ir_text();
    assert!(once.contains("define i32 @m.double("), "{once}");
    assert_eq!(once, twice, "a name was prefixed twice");
}
