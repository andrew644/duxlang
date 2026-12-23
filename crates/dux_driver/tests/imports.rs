use dux_ast::{Decl, Program};
use dux_diag::{Diagnostic, Severity};
use dux_driver::{analyze, analyze_with};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A directory of `.dux` files that disappears when the test is done with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(files: &[(&str, &str)]) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "dux-import-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().expect("a module directory")).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Scratch(dir)
    }

    fn entry(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn errors(diagnostics: &[Diagnostic]) -> Vec<String> {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message.clone())
        .collect()
}

fn modules(program: &Program) -> Vec<(String, usize)> {
    program
        .decls
        .iter()
        .filter_map(|decl| match decl {
            Decl::Namespace(decl) => Some((decl.name.name.clone(), decl.decls.len())),
            _ => None,
        })
        .collect()
}

#[test]
fn an_import_brought_the_package_it_named_in_beside_the_one_read() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\nimport tools.helpers\nfn main() { println(\"hi\") }\n",
        ),
        (
            "tools/helpers.dux",
            "package tools.helpers\nfn note(x: i32) -> i32 {\n    return x\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    assert_eq!(errors(&analyzed.diagnostics), Vec::<String>::new());
    assert_eq!(modules(&analyzed.program), vec![("helpers".to_string(), 1)]);
}

#[test]
fn a_package_two_files_import_is_read_once() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\nimport tools.a\nimport tools.b\nfn main() { println(\"hi\") }\n",
        ),
        (
            "tools/a.dux",
            "package tools.a\nimport tools.shared\nfn one() { return }\n",
        ),
        (
            "tools/b.dux",
            "package tools.b\nimport tools.shared\nfn two() { return }\n",
        ),
        (
            "tools/shared.dux",
            "package tools.shared\nfn common() { return }\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    assert_eq!(errors(&analyzed.diagnostics), Vec::<String>::new());
    let names: Vec<String> = modules(&analyzed.program)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names.iter().filter(|name| **name == "shared").count(),
        1,
        "one package, however many asked for it: {names:?}"
    );
}

#[test]
fn an_import_that_named_no_package_is_said_where_it_was_written() {
    let scratch = Scratch::new(&[(
        "main.dux",
        "package main\nimport our.nothing\nfn main() { println(\"hi\") }\n",
    )]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    let reported = errors(&analyzed.diagnostics);
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        reported[0].contains("our.nothing"),
        "the complaint names the package: {reported:?}"
    );
    let span = analyzed.diagnostics[0].span.expect("the import statement");
    assert_eq!(
        analyzed.sources.name_of(span.file),
        scratch.entry("main.dux").display().to_string(),
        "the complaint is in the file that asked"
    );
}

#[test]
fn an_import_that_wrote_half_a_name_is_told_the_whole_one() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\nimport helpers\nfn main() { println(\"hi\") }\n",
        ),
        (
            "tools/helpers.dux",
            "package tools.helpers\nfn note(x: i32) -> i32 {\n    return x\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    let reported = errors(&analyzed.diagnostics);
    assert_eq!(reported.len(), 1, "{reported:?}");
    let help = analyzed.diagnostics[0]
        .help
        .clone()
        .expect("a way to fix it");
    assert!(
        help.contains("write the whole package name in the import")
            && help.contains("tools.helpers"),
        "the help gives the whole name: {help}"
    );
}

#[test]
fn a_package_the_standard_library_does_not_ship_yet_is_a_milestone_gap() {
    let scratch = Scratch::new(&[(
        "main.dux",
        "package main\nimport std.net\nfn main() { println(\"hi\") }\n",
    )]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    let blocking: Vec<String> = analyzed
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error && d.code != dux_diag::code::UNSUPPORTED_IN_BUILD)
        .map(|d| d.message.clone())
        .collect();
    assert_eq!(
        blocking,
        Vec::<String>::new(),
        "an unwritten piece of `std` is a gap in this build, not a verdict: {blocking:?}"
    );
    assert!(analyzed
        .diagnostics
        .iter()
        .any(|d| d.message.contains("std.net")));
}

#[test]
fn a_build_sees_its_own_directory_and_the_ones_it_was_told_about() {
    let scratch = Scratch::new(&[("main.dux", "package main\nfn main() { }\n")]);
    let roots = dux_driver::package_roots(&scratch.entry("main.dux"), &[]);
    assert_eq!(
        roots,
        vec![std::fs::canonicalize(scratch.0.clone()).expect("the scratch directory is a place")],
        "the build is rooted where the file was named, and nothing above it is looked at"
    );
    let with_deps = dux_driver::package_roots(
        &scratch.entry("main.dux"),
        &[
            PathBuf::from("/somewhere/shared"),
            PathBuf::from("/again/shared"),
        ],
    );
    assert_eq!(with_deps.len(), 3, "{with_deps:?}");
    assert_eq!(
        with_deps[0],
        std::fs::canonicalize(scratch.0.clone()).expect("the scratch directory is a place")
    );
}

#[test]
fn a_package_imported_under_two_words_answers_to_both() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\n\nimport ledger\nimport ledger as book\n\nfn main() {\n    println($\"{}\", ledger.total() + book.TAX)\n}\n",
        ),
        (
            "ledger.dux",
            "package ledger\n\nconst TAX: i32 = 7\n\nfn total() -> i32 {\n    return 40\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    assert_eq!(
        errors(&analyzed.diagnostics),
        Vec::<String>::new(),
        "one package, two words for it: both say the same thing"
    );
}

#[test]
fn a_word_one_package_binds_for_another_is_still_its_own() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\n\nimport game\n\nfn main() {\n    println($\"{}\", game.walk())\n}\n",
        ),
        (
            "game.dux",
            "package game\n\nimport ledger as book\n\nfn walk() -> i32 {\n    return book.total() + book.TAX\n}\n",
        ),
        (
            "ledger.dux",
            "package ledger\n\nconst TAX: i32 = 7\n\nfn total() -> i32 {\n    return 40\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    assert_eq!(
        errors(&analyzed.diagnostics),
        Vec::<String>::new(),
        "the alias belongs to the file that wrote it, wherever that file sits"
    );
}

#[test]
fn a_root_named_twice_is_read_once() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\n\nimport ledger\n\nfn main() {\n    println($\"{}\", ledger.total())\n}\n",
        ),
        (
            "lib/books.dux",
            "package ledger\n\nfn total() -> i32 {\n    return 7\n}\n",
        ),
    ]);
    let entry = scratch.entry("main.dux");
    let twice = vec![entry
        .parent()
        .expect("a program is written somewhere")
        .to_path_buf()];
    let analyzed = analyze_with(&entry, &twice).expect("reads");
    assert_eq!(
        errors(&analyzed.diagnostics),
        Vec::<String>::new(),
        "the directory the program lives in, named again as a dep, is one root and not two"
    );
}

#[test]
fn two_files_that_wrote_one_package_name_make_one_scope() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\n\nfn main() {\n    println($\"{}\", twice(3))\n}\n",
        ),
        (
            "doubling.dux",
            "package main\n\nfn twice(n: i32) -> i32 {\n    return n + n\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("the program reads");
    assert_eq!(errors(&analyzed.diagnostics), Vec::<String>::new());
}

#[test]
fn a_package_written_twice_in_one_package_is_refused_once() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\n\nfn twice(n: i32) -> i32 {\n    return n + n\n}\nfn main() { }\n",
        ),
        (
            "again.dux",
            "package main\n\nfn twice(n: i32) -> i32 {\n    return n + n\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("the program reads");
    let reported = errors(&analyzed.diagnostics);
    assert!(
        reported
            .iter()
            .any(|error| error.contains("`twice`") && error.contains("more than once")),
        "one package holds each name once: {reported:?}"
    );
}

#[test]
fn a_deps_directory_lends_a_package_the_build_never_saw_beside_its_own() {
    let scratch = Scratch::new(&[
        (
            "app/main.dux",
            "package main\nimport far.greet\n\nfn main() {\n    println(greet.hi())\n}\n",
        ),
        (
            "shared/greet.dux",
            "package far.greet\n\nfn hi() -> string {\n    return \"hi\"\n}\n",
        ),
    ]);
    let analyzed =
        dux_driver::analyze_with(&scratch.entry("app/main.dux"), &[scratch.entry("shared")])
            .expect("the program reads");
    assert_eq!(errors(&analyzed.diagnostics), Vec::<String>::new());
    assert_eq!(modules(&analyzed.program), vec![("greet".to_string(), 1)]);
}

#[test]
fn a_directory_that_was_not_offered_lends_nothing() {
    let scratch = Scratch::new(&[
        (
            "app/main.dux",
            "package main\nimport far.greet\n\nfn main() {\n    println(greet.hi())\n}\n",
        ),
        (
            "shared/greet.dux",
            "package far.greet\n\nfn hi() -> string {\n    return \"hi\"\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("app/main.dux")).expect("the program reads");
    let reported = errors(&analyzed.diagnostics);
    assert!(
        reported.iter().any(|error| error.contains("far.greet")),
        "a directory the build was never told about holds nothing it may take: {reported:?}"
    );
}

#[test]
fn the_prelude_a_program_reads_is_the_one_in_the_binary() {
    let main = "package main\n\nfn main() {\n    bag: HashMap<string, i32> = HashMap<string, i32>.new()\n    println($\"{}\", bag.len())\n}\n";
    let scratch = Scratch::new(&[("main.dux", main)]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("the program reads");
    assert_eq!(errors(&analyzed.diagnostics), Vec::<String>::new());
    let records: Vec<String> = analyzed
        .program
        .decls
        .iter()
        .filter_map(|decl| match decl {
            Decl::Struct(decl) => Some(decl.name.name.clone()),
            _ => None,
        })
        .collect();
    assert!(
        records.iter().any(|name| name == "HashMap"),
        "the prelude comes with the compiler, not with the tree: {records:?}"
    );
}

#[test]
fn a_directory_named_std_beside_a_program_lends_no_package() {
    let local = "fn note(n: i32) -> i32 {\n    return n\n}\n";
    let main =
        "package main\n\nimport std.helpers\n\nfn main() {\n    println($\"{}\", helpers.note(6))\n}\n";
    let scratch = Scratch::new(&[("std/helpers.dux", local), ("main.dux", main)]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("the program reads");
    let reported = errors(&analyzed.diagnostics);
    assert!(
        reported.iter().any(|error| error.contains("std.helpers")),
        "a directory called `std` says nothing about the packages it holds, and \
         nothing there is the standard library: {reported:?}"
    );
}

#[test]
fn a_file_that_writes_a_std_package_name_is_refused() {
    let local = "package std.prelude\n\nfn shipped() -> i32 {\n    return 6\n}\n";
    let main = "package main\n\nfn main() {\n    println($\"{}\", shipped())\n}\n";
    let scratch = Scratch::new(&[("std/prelude.dux", local), ("main.dux", main)]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("the program reads");
    let reported = errors(&analyzed.diagnostics);
    assert!(
        reported
            .iter()
            .any(|error| error.contains("std.prelude") && error.contains("standard library")),
        "`std` is the standard library's name space to give: {reported:?}"
    );
}

#[test]
fn a_word_written_shorter_reaches_types_and_patterns_too() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\n\
             import ledger as book\n\
             \n\
             fn main() {\n    \
                 row := book.Row { count: 2 }\n    \
                 println($\"{}\", shown(row))\n    \
                 match book.Shade::Red {\n        \
                     book.Shade::Red => println($\"{}\", 1),\n        \
                     book.Shade::Blue => println($\"{}\", 2),\n    \
                 }\n\
             }\n\
             \n\
             fn shown(row: book.Row) -> i32 {\n    \
                 return row.count\n\
             }\n",
        ),
        (
            "ledger.dux",
            "package ledger\n\
             \n\
             struct Row {\n    \
                 count: i32,\n\
             }\n\
             \n\
             enum Shade {\n    \
                 Red,\n    \
                 Blue,\n\
             }\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    assert_eq!(
        errors(&analyzed.diagnostics),
        Vec::<String>::new(),
        "the file says `book` and every name written through it means `ledger`"
    );
}

#[test]
fn a_package_word_a_file_never_wrote_is_said_there() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\n\nimport game\n\nfn main() {\n    println($\"{}\", game.walk())\n}\n",
        ),
        (
            "game.dux",
            "package game\n\nfn walk() -> i32 {\n    return ledger.total()\n}\n",
        ),
        (
            "ledger.dux",
            "package ledger\n\nfn total() -> i32 {\n    return 40\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    assert_eq!(
        errors(&analyzed.diagnostics),
        vec!["`ledger` is a package this file did not import".to_string()],
        "`game` did not write that import, and no other file may write it for it"
    );
}

#[test]
fn a_package_reaches_its_own_names_the_way_it_says_them() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\n\nimport game\n\nfn main() {\n    println($\"{}\", game.walk())\n}\n",
        ),
        (
            "game.dux",
            "package game\n\nfn walk() -> i32 {\n    return game.seen() + 1\n}\n\nfn seen() -> i32 {\n    return 41\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    assert_eq!(
        errors(&analyzed.diagnostics),
        Vec::<String>::new(),
        "a package's own files may say its name: nothing else has to"
    );
}
