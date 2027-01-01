use dux_ast::{Imports, Program};
use dux_diag::Diagnostic;
use dux_hir::resolve_imports;
use dux_source::SourceMap;
use std::path::PathBuf;

const EXAMPLE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../example");
const PRELUDE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../std/prelude.dux");

/// Every Dux source under a directory, deepest last. A program is a directory
/// and the file it is named for, so the review samples are one level down from
/// where they used to sit.
fn dux_files(dir: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut walking: Vec<PathBuf> = vec![PathBuf::from(dir)];
    while let Some(directory) = walking.pop() {
        for entry in std::fs::read_dir(&directory)
            .unwrap_or_else(|e| panic!("{} is readable: {e}", directory.display()))
            .flatten()
        {
            let path = entry.path();
            if path.is_dir() {
                walking.push(path);
            } else if path.extension().is_some_and(|end| end == "dux") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The prelude, spliced the way the driver splices it into every program. A
/// bound that names `Ord` means the prelude's `Ord`, and a check that cannot
/// see it would report a program that is fine.
fn prelude_decls() -> Vec<dux_ast::Decl> {
    let mut sources = SourceMap::new();
    let file = sources.add(
        "prelude.dux",
        std::fs::read_to_string(PRELUDE).expect("prelude"),
    );
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed.diagnostics.is_empty(),
        "the prelude must parse: {:?}",
        parsed.diagnostics
    );
    parsed.program.decls
}

fn diagnose(source: &str) -> Vec<Diagnostic> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source.to_string());
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed
            .diagnostics
            .iter()
            .all(|d| d.code == dux_diag::code::UNSUPPORTED_IN_BUILD),
        "fixture must parse: {:?}",
        parsed.diagnostics
    );
    let mut program = parsed.program;
    resolve_reached(&mut program).diagnostics
}

/// Resolve a program the way a build does: the words its imports wrote reached
/// a package, and each package is one word — its own (D53). A test's names all
/// belong to one file, so one table says everything that file wrote.
fn resolve_reached(program: &mut Program) -> dux_hir::Resolution {
    let mut reaches = Imports::default();
    let own = program
        .package
        .clone()
        .map(|name| name.name)
        .unwrap_or_else(|| "main".to_string());
    reaches.home_of(dux_source::FileId(0), &own, "");
    for import in &program.imports {
        reaches.write(import.span.file, import.binding(), &import.package);
        reaches.hold(&import.package);
    }
    resolve_imports(program, &reaches)
}

fn codes(source: &str) -> Vec<&'static str> {
    diagnose(source).iter().map(|d| d.code).collect()
}

#[test]
fn a_clean_program_resolves_without_a_word() {
    assert_eq!(
        codes(
            "package main

const KI: usize = 1024
global hits: i32 = 0

fn bump() -> i32 {
    hits += 1
    return hits
}

fn main() {
    page := KI + 1
    bump()
    println($\"{} {}\", hits, page)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn an_undeclared_name_is_e0110_and_every_use_is_reported() {
    let diagnostics = diagnose(
        "fn main() {
    a := nope
    b := nope + 1
    println(\"x\")
}
",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, vec!["E0110", "E0110"]);
    assert!(diagnostics
        .iter()
        .all(|d| d.message.contains("cannot find `nope` in this scope")));
    assert!(diagnostics.iter().all(|d| d.span.is_some()));
}

#[test]
fn a_misspelled_name_is_answered_with_the_name_it_reached_for() {
    let diagnostics = diagnose(
        "fn main() {
    length := 1
    println($\"{lenght}\")
}
",
    );
    let misspelling = diagnostics
        .iter()
        .find(|d| d.code == "E0110")
        .expect("the misspelled name is reported");
    assert_eq!(misspelling.message, "cannot find `lenght` in this scope");
    assert_eq!(
        misspelling.help.as_deref(),
        Some("a name that looks like `lenght` is in scope: `length`"),
        "{misspelling:?}"
    );
}

#[test]
fn a_word_allocation_used_to_answer_with_says_the_word_that_replaced_it() {
    let diagnostics = diagnose(
        "fn main() {
    cell := new(i32)
    del(cell)
}
",
    );
    for (word, saying) in [
        ("new", "there is no `new`: one cell is built by `make(T)`"),
        (
            "del",
            "there is no `del`: any owner is given back by `free(x)`",
        ),
    ] {
        let retired = diagnostics
            .iter()
            .find(|d| d.code == "E0110" && d.message.contains(word))
            .unwrap_or_else(|| panic!("`{word}` is reported: {diagnostics:?}"));
        assert_eq!(retired.help.as_deref(), Some(saying), "{retired:?}");
    }
    assert_eq!(
        codes("fn del(x: i32) {}\n\nfn new(x: i32) -> i32 {\n    return x\n}\n\nfn main() {\n    del(new(1))\n}\n"),
        Vec::<&'static str>::new(),
        "a program that binds either word for its own work is heard as itself"
    );
}

#[test]
fn a_call_that_supplies_the_wrong_number_of_arguments_is_e0112() {
    let declares_add = "fn add(a: i32, b: i32) -> i32 {
    return a + b
}
";
    assert_eq!(
        codes(&format!("{declares_add}fn main() {{\n    add(1)\n}}\n")),
        vec!["E0112"]
    );
    assert_eq!(
        codes(&format!(
            "{declares_add}fn main() {{\n    add(1, 2, 3)\n}}\n"
        )),
        vec!["E0112"]
    );
    assert_eq!(
        codes(&format!("{declares_add}fn main() {{\n    add(1, 2)\n}}\n")),
        Vec::<&'static str>::new()
    );
}

#[test]
fn a_tuple_is_one_value_and_travels_as_one_argument() {
    assert_eq!(
        codes(
            "fn add(a: i32, b: i32) -> i32 {
    return a + b
}

fn main() {
    add((1, 2))
}
"
        ),
        // one tuple is one value, so one argument next to two parameters is
        // an arity error and the checker says so.
        vec!["E0112"]
    );
}

#[test]
fn extern_and_builtin_calls_escape_the_arity_check() {
    assert_eq!(
        codes(
            "extern \"C\" {
    fn printf(fmt: *c_char) -> i32
}

fn main() {
    printf(c\"a %d %s\\n\", 1, \"two\")
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    make(i32)
    makes(i32, 4)
    println($\"{}\", 1)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn duplicate_top_level_definitions_and_parameters_are_e0111() {
    assert_eq!(
        codes(
            "fn f() {}

fn f() {}

fn main() {
    f()
}
"
        ),
        vec!["E0111"]
    );
    assert_eq!(
        codes(
            "struct S {
    x: i32,
}

enum S {
    A
}

fn main() {}
"
        ),
        vec!["E0111"]
    );
    assert_eq!(
        codes(
            "fn f(a: i32, a: i32) {}

fn main() {}
"
        ),
        vec!["E0111"]
    );
}

#[test]
fn shadowing_is_not_a_duplicate() {
    assert_eq!(
        codes(
            "global g: i32 = 0

fn f(g: i32) -> i32 {
    inner := g + 1
    return inner
}

fn main() {
    g += 1
    println($\"{}\", f(2))
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn scopes_follow_the_block_tree() {
    assert_eq!(
        codes(
            "fn main() {
    {
        hidden := 1
    }
    println($\"{}\", hidden)
}
"
        ),
        vec!["E0110"]
    );
    assert_eq!(
        codes(
            "fn main() {
    for i := 0, i < 3, i += 1 {
        use_me := i
        println($\"{}\", use_me)
    }
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    for i, v in xs {
        println($\"{}{}\", i, v)
    }
}
"
        ),
        vec!["E0110"]
    );
    assert_eq!(
        codes(
            "fn main() {
    x := 1
    x := x + 1
    println($\"{}\", x)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn pattern_bindings_scope_to_their_body_only() {
    assert_eq!(
        codes(
            "fn find() -> Option<i32> {
    return None
}

fn main() {
    if Some(v) := find() {
        println($\"{}\", v)
    }
    println($\"{}\", v)
}
"
        ),
        vec!["E0110"]
    );
    assert_eq!(
        codes(
            "fn find() -> Option<i32> {
    return None
}

fn main() {
    if Some(v) := find() {
        println($\"{}\", v)
    }
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn next() -> Option<i32> {
    return None
}

fn take(n: i32) {}

fn main() {
    for Some(n) := next() {
        take(n)
    }
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn interpolation_holes_are_uses() {
    assert_eq!(
        codes(
            "fn main() {
    println($\"value={mystery}\")
}
"
        ),
        vec!["E0110"]
    );
    assert_eq!(
        codes(
            "fn main() {
    m := 1
    println($\"value={m} {}\", m)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn forward_references_work_in_both_directions() {
    assert_eq!(
        codes(
            "fn main() {
    helper()
}

fn helper() {}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    println($\"{}\", LATER)
}

const LATER: i32 = 7
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn universe_names_are_always_available() {
    assert_eq!(
        codes(
            "fn main() {
    o := Some(1)
    n: Option<i32> = None
    r := Ok(2)
    e := Err(\"x\")
    free(e)
    println($\"{} {} {} {}\", o, n, r, e)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    p := &mystery_box
    free(p)
}
"
        ),
        vec!["E0110"]
    );
}

#[test]
fn imports_and_c_namespaces_resolve_as_namespaces() {
    assert_eq!(
        codes(
            "import std.fmt
import std.mem

fn main() {
    fmt.println(\"x\")
    mem.Arena.new(8)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "extern \"C\" {
    #[c_link(name = \"ctime\")]
    fn time(t: *i64) -> i64
}

fn main() {
    secs := time(None)
    println($\"{}\", secs)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn methods_on_values_are_not_resolved_as_free_names() {
    assert_eq!(
        codes(
            "struct S {
    x: i32,
}

impl S {
    fn get(self) -> i32 {
        return self.x
    }

    fn twice(self) -> i32 {
        return self.get() * 2
    }
}

fn main() {
    s := S { x: 1 }
    println($\"{}\", s.twice())
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn a_missing_or_malformed_main_is_reported_once() {
    assert_eq!(codes("fn other() {}\n"), vec!["E0100"]);
    assert_eq!(
        codes(
            "fn main(a: i32) {}
"
        ),
        vec!["E0101"]
    );
    assert_eq!(
        codes(
            "fn main() -> string {
    return \"x\"
}
"
        ),
        vec!["E0101"]
    );
    assert_eq!(
        codes(
            "fn main() -> i32 {
    return 0
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn wildcards_and_underscore_bindings_are_not_uses() {
    assert_eq!(
        codes(
            "fn two() -> i32 {
    return 2
}

fn main() {
    _ := two()
    for _ in 0..3 {
        print(\"x\")
    }
}
"
        ),
        Vec::<&'static str>::new()
    );
}

/// One `.dux` file, read and parsed on its own.
fn parsed_file(path: &std::path::Path) -> dux_parser::Parsed {
    let source = std::fs::read_to_string(path).expect("example is readable");
    let mut sources = SourceMap::new();
    let file = sources.add(path.display().to_string(), source);
    let lexed = dux_lexer::lex(&sources, file);
    dux_parser::parse(&sources, &lexed.tokens)
}

/// A directory gathered the way a build gathers it: the entry file's own
/// declarations at the front, every other `package main` file merged in beside
/// them, and each package an import names arriving under the package's own
/// word. A program is one directory, and resolving a file of it alone would
/// say `main` is missing.
///
/// The table that comes back says what the files wrote; every file of a test
/// directory shares one file number, so it records bindings and nothing else —
/// which files may name which packages is the driver's business to say.
fn gathered(entry: &std::path::Path) -> (Program, Imports) {
    let mut program = parsed_file(entry).program;
    let here = entry.parent().expect("a program is a directory");
    let mut siblings: Vec<PathBuf> = std::fs::read_dir(here)
        .expect("a program directory is readable")
        .flatten()
        .map(|item| item.path())
        .filter(|path| path.extension().is_some_and(|end| end == "dux"))
        .filter(|path| path != entry)
        .collect();
    siblings.sort();
    let mut held: std::collections::BTreeMap<String, Vec<dux_ast::Decl>> = Default::default();
    let mut seen: std::collections::HashSet<String> = Default::default();
    let mut imports: Vec<(dux_ast::Import, dux_source::Span)> = Vec::new();
    let mut read = siblings.clone();
    read.push(entry.to_path_buf());
    for path in &read {
        for import in parsed_file(path).program.imports.iter().cloned() {
            imports.push((import, dux_source::Span::new(dux_source::FileId(0), 0, 0)));
        }
    }
    for path in siblings {
        let parsed = parsed_file(&path);
        let package = parsed
            .program
            .package
            .clone()
            .map(|name| name.name)
            .unwrap_or_else(|| "main".to_string());
        if package == "main" {
            program.decls.extend(parsed.program.decls);
            continue;
        }
        held.insert(package, parsed.program.decls);
    }
    let mut reaches = Imports::default();
    for (import, span) in imports {
        reaches.write(dux_source::FileId(0), import.binding(), &import.package);
        let own = dux_ast::own_word(&import.package).to_string();
        if !seen.insert(own.clone()) {
            continue;
        }
        let Some(decls) = held.get(&import.package) else {
            continue;
        };
        program
            .decls
            .push(dux_ast::Decl::Namespace(dux_ast::NamespaceDecl {
                setup: Vec::new(),
                private: false,
                name: dux_ast::Ident { name: own, span },
                decls: decls.clone(),
                span,
            }));
    }
    (program, reaches)
}

/// The programs of a directory: each is a directory holding the file it is
/// named for.
fn programs(dir: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = dux_files(dir)
        .into_iter()
        .filter(|path| {
            path.file_stem().is_some_and(|stem| {
                stem == path
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|d| d.to_os_string())
                    .unwrap_or_default()
            })
        })
        .collect();
    found.sort();
    found
}

#[test]
fn the_normative_corpus_resolves_without_a_single_diagnostic() {
    let mut offenders = Vec::new();
    for path in programs(EXAMPLE_DIR) {
        let parsed = parsed_file(&path);
        let blocking: Vec<&Diagnostic> = parsed
            .diagnostics
            .iter()
            .filter(|d| {
                d.severity == dux_diag::Severity::Error
                    && d.code != dux_diag::code::UNSUPPORTED_IN_BUILD
            })
            .collect();
        if !blocking.is_empty() {
            continue;
        }
        let (mut program, reaches) = gathered(&path);
        program.decls = prelude_decls().into_iter().chain(program.decls).collect();
        let diagnostics = resolve_imports(&mut program, &reaches).diagnostics;
        if !diagnostics.is_empty() {
            offenders.push(format!(
                "{}: {:?}",
                path.file_stem().unwrap().to_string_lossy(),
                diagnostics
                    .iter()
                    .map(|d| (d.code, d.message.clone()))
                    .collect::<Vec<_>>()
            ));
        }
    }
    assert!(
        offenders.is_empty(),
        "the resolver must stay silent on the review samples:\n{}",
        offenders.join("\n")
    );
    let example_count = programs(EXAMPLE_DIR).len();
    assert!(
        example_count >= 12,
        "the corpus should still be reviewed as a whole: {example_count} files"
    );
}

#[test]
fn an_impls_parameters_reach_its_method_bodies() {
    assert_eq!(
        codes(
            "struct Buf<T> {
    data: *T,
}

impl Buf<T> {
    fn one() -> Buf<T> {
        return Buf<T> { data: make(T) }
    }

    fn many(n: usize) -> []T {
        return makes(T, n)
    }
}

fn main() {
    b := Buf<i32>.one()
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn a_name_that_is_not_an_impls_parameter_is_still_unknown_in_its_methods() {
    assert_eq!(
        codes(
            "struct Buf<T> {
    data: *T,
}

impl Buf<T> {
    fn one() -> Buf<T> {
        return Buf<T> { data: make(Z) }
    }
}

fn main() {
    b := Buf<i32>.one()
}
"
        ),
        vec![dux_diag::code::UNDECLARED]
    );
}

/// Every declaration is read on its own, and a number of them at once. What
/// they say must still come back in the order the program wrote them: the
/// report of a program is pinned, and a cache or a thread that reordered a
/// warning would be a broken one (D56).
#[test]
fn a_programs_many_complaints_come_back_in_the_order_it_wrote_them() {
    let mut source = String::from("package t\n\nfn main() {\n}\n");
    for place in 0..200 {
        source.push_str(&format!(
            "\nfn f{place}() {{\n    nothing_here_{place}()\n}}\n"
        ));
    }
    let said = diagnose(&source);
    assert_eq!(said.len(), 200, "every body names a name that is not there");
    let starts: Vec<u32> = said
        .iter()
        .map(|d| {
            d.span
                .expect("every complaint names where it was written")
                .start
        })
        .collect();
    let mut sorted = starts.clone();
    sorted.sort_unstable();
    assert_eq!(
        starts, sorted,
        "the complaints are in the order they were written"
    );
}

/// What one declaration steps on another's name is said before any of the
/// bodies are read, so a program whose names collide says so ahead of what its
/// bodies reach for.
#[test]
fn a_name_stepped_on_is_said_before_the_bodies_are_read() {
    let source =
        "package t\n\nfn twice() {\n    nothing_here()\n}\n\nfn twice() {\n}\n\nfn main() {\n}\n";
    let said = diagnose(source);
    let stepped = said
        .iter()
        .position(|d| d.code == dux_diag::code::DUPLICATE_DEFINITION)
        .expect("the second `twice` is said to step on the first");
    let missing = said
        .iter()
        .position(|d| d.code == dux_diag::code::UNDECLARED)
        .expect("the body names a name that is not there");
    assert!(
        stepped < missing,
        "what the names of the program are is settled before what its bodies say: {said:?}"
    );
}
