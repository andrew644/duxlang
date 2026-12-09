use dux_ast::{Decl, Program};
use dux_diag::{Diagnostic, Severity};
use dux_driver::analyze;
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
            Decl::Module(decl) => Some((decl.name.name.clone(), decl.decls.len())),
            _ => None,
        })
        .collect()
}

#[test]
fn an_import_brought_the_file_it_named_in_beside_the_one_read() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\nimport \"std/helpers\"\nfn main() { println(\"hi\") }\n",
        ),
        (
            "std/helpers.dux",
            "package helpers\nfn note(x: i32) -> i32 {\n    return x\n}\n",
        ),
    ]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    assert_eq!(errors(&analyzed.diagnostics), Vec::<String>::new());
    assert_eq!(modules(&analyzed.program), vec![("helpers".to_string(), 1)]);
}

#[test]
fn a_module_two_files_import_is_read_once() {
    let scratch = Scratch::new(&[
        (
            "main.dux",
            "package main\nimport \"std/a\"\nimport \"std/b\"\nfn main() { println(\"hi\") }\n",
        ),
        ("std/a.dux", "import \"std/shared\"\nfn one() { return }\n"),
        ("std/b.dux", "import \"std/shared\"\nfn two() { return }\n"),
        ("std/shared.dux", "fn common() { return }\n"),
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
        "one file, however many asked for it: {names:?}"
    );
}

#[test]
fn a_module_that_is_not_there_is_said_where_it_was_asked_for() {
    let scratch = Scratch::new(&[(
        "main.dux",
        "package main\nimport \"std/nothing\"\nfn main() { println(\"hi\") }\n",
    )]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("reads");
    let reported = errors(&analyzed.diagnostics);
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        reported[0].contains("nothing"),
        "the complaint names the module: {reported:?}"
    );
    let span = analyzed.diagnostics[0].span.expect("the import statement");
    assert_eq!(
        analyzed.sources.name_of(span.file),
        scratch.entry("main.dux").display().to_string(),
        "the complaint is in the file that asked"
    );
}

#[test]
fn a_module_the_standard_library_does_not_ship_yet_is_a_milestone_gap() {
    let scratch = Scratch::new(&[(
        "main.dux",
        "package main\nimport \"std/net\"\nfn main() { println(\"hi\") }\n",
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
        .any(|d| d.message.contains("std/net")));
}

#[test]
fn a_module_is_searched_for_nearest_first() {
    let scratch = Scratch::new(&[("main.dux", "package main\nfn main() { }\n")]);
    let roots = dux_driver::module_roots(&scratch.entry("main.dux"));
    assert_eq!(
        roots.first(),
        Some(&scratch.0),
        "the directory of the file that was named answers first: {roots:?}"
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
fn a_programs_own_std_directory_does_not_stand_in_for_the_binaries() {
    let local = "fn shipped() -> i32 {\n    return 6\n}\n";
    let main = "package main\n\nfn main() {\n    println($\"{}\", shipped())\n}\n";
    let scratch = Scratch::new(&[("std/prelude.dux", local), ("main.dux", main)]);
    let analyzed = analyze(&scratch.entry("main.dux")).expect("the program reads");
    let reported = errors(&analyzed.diagnostics);
    assert!(
        reported.iter().any(|error| error.contains("shipped")),
        "the `std` beside a program is not the standard library, so what it declares \
         is not in scope: {reported:?}"
    );
}
