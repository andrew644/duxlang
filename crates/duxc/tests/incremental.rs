//! A build that was asked the same question keeps the answer it gave.
//!
//! These tests build the same program twice and look at what the second build
//! touched: the object and the executable must be the ones written the first
//! time, and must still be what the program says. Then they change one thing
//! the machine code is made of and insist the build answers again.

use std::path::{Path, PathBuf};
use std::process::Command;

const SCRATCH_DIR: &str = env!("CARGO_TARGET_TMPDIR");

#[derive(Debug)]
struct Build {
    stdout: String,
    stderr: String,
    code: i32,
}

/// A build of the `named` program, in its own corner of the target directory.
struct Program {
    home: PathBuf,
    source: PathBuf,
    out: PathBuf,
}

impl Program {
    fn new(named: &str, source: &str) -> Program {
        let home = Path::new(SCRATCH_DIR).join(named);
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("the corner of the target dir is writable");
        let file = home.join("program.dux");
        std::fs::write(&file, source).expect("the program is writable");
        Program {
            out: home.join("artifacts"),
            home,
            source: file,
        }
    }

    fn write(&self, source: &str) {
        std::fs::write(&self.source, source).expect("the program is writable");
    }

    fn text_of(&self, path: &Path) -> String {
        std::fs::read_to_string(path).expect("a file the build wrote is readable")
    }

    fn build(&self, extra: &[&str]) -> Build {
        let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
            .arg("build")
            .arg(&self.source)
            .arg("--out-dir")
            .arg(&self.out)
            .args(extra)
            .output()
            .expect("duxc is runnable");
        Build {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            code: output.status.code().unwrap_or(-1),
        }
    }

    fn run(&self, extra: &[&str]) -> Build {
        let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
            .arg("run")
            .arg(&self.source)
            .arg("--out-dir")
            .arg(&self.out)
            .args(extra)
            .output()
            .expect("duxc is runnable");
        Build {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            code: output.status.code().unwrap_or(-1),
        }
    }

    fn object(&self) -> PathBuf {
        self.out.join("program.o")
    }

    fn executable(&self) -> PathBuf {
        self.out.join("program")
    }

    fn test_(&self, extra: &[&str]) -> Build {
        let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
            .arg("test")
            .arg(&self.source)
            .arg("--out-dir")
            .arg(&self.out)
            .args(extra)
            .output()
            .expect("duxc is runnable");
        Build {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            code: output.status.code().unwrap_or(-1),
        }
    }

    /// Pretend a file the build wrote was written long ago, so that a build
    /// which rewrites it can be told from one which does not.
    fn age(&self, file: &Path) {
        let written = std::fs::File::options()
            .write(true)
            .open(file)
            .unwrap_or_else(|e| panic!("{} is openable: {e}", file.display()));
        written
            .set_modified(OLD)
            .expect("a file the build wrote can be aged");
    }

    fn mtime_of(&self, file: &Path) -> std::time::SystemTime {
        std::fs::metadata(file)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
    }

    /// Pretend the object and the executable were written long ago, so that a
    /// build which rewrites them can be told from one which does not.
    fn age_them(&self) {
        for file in [self.object(), self.executable()] {
            self.age(&file);
        }
    }

    fn grown_since(&self) -> Vec<String> {
        [self.object(), self.executable()]
            .into_iter()
            .filter(|file| self.mtime_of(file) > long_ago())
            .map(|file| file.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }
}

/// Long ago, and before any test could have written a file.
const OLD: std::time::SystemTime = std::time::SystemTime::UNIX_EPOCH;

const FIRST: &str = "package main\n\nfn main() {\n    println(\"one\")\n}\n";
const SECOND: &str = "package main\n\nfn main() {\n    println(\"two\")\n}\n";

#[test]
fn a_build_asked_the_same_question_twice_leaves_the_answer_alone() {
    let program = Program::new("same-question", FIRST);
    let first = program.build(&[]);
    assert_eq!(first.code, 0, "the first build went well:\n{first:?}");
    assert!(
        first.stdout.contains("wrote"),
        "a build that wrote says so: {:?}",
        first.stdout
    );
    program.age_them();
    let second = program.build(&[]);
    assert_eq!(second.code, 0, "the second build went well:\n{second:?}");
    assert_eq!(
        program.grown_since(),
        Vec::<String>::new(),
        "nothing changed, so nothing was written again"
    );
    assert!(
        second.stdout.contains("left") && second.stdout.contains("as it was"),
        "a build that kept what was there says that instead: {:?}",
        second.stdout
    );
    let ran = program.run(&[]);
    assert_eq!(ran.stdout, "one\n", "and the program still says one");
}

#[test]
fn a_question_that_changed_is_answered_again() {
    let program = Program::new("changed-question", FIRST);
    program.build(&[]);
    program.write(SECOND);
    let build = program.build(&[]);
    assert_eq!(build.code, 0, "the rebuild went well:\n{build:?}");
    assert!(
        !program.grown_since().is_empty(),
        "the text changed, so the machine code was written again"
    );
    assert_eq!(program.run(&[]).stdout, "two\n");
}

#[test]
fn a_package_that_changed_is_answered_again() {
    let program = Program::new(
        "changed-package",
        "package main\nimport helpers\n\nfn main() {\n    println(\"{}\", helpers.two())\n}\n",
    );
    let helpers = program.home.join("helpers");
    std::fs::create_dir_all(&helpers).expect("the package dir is creatable");
    std::fs::write(
        helpers.join("count.dux"),
        "package helpers\n\nfn two() -> i64 {\n    return 2\n}\n",
    )
    .expect("the package file is writable");
    let first = program.build(&[]);
    assert_eq!(first.code, 0, "the first build went well:\n{first:?}");
    program.age_them();
    assert!(
        program.build(&[]).code == 0 && program.grown_since().is_empty(),
        "nothing changed: {:?}",
        program.grown_since()
    );
    std::fs::write(
        helpers.join("count.dux"),
        "package helpers\n\nfn two() -> i64 {\n    return 3\n}\n",
    )
    .expect("the package file is writable");
    let build = program.build(&[]);
    assert_eq!(build.code, 0, "the rebuild went well:\n{build:?}");
    assert!(
        !program.grown_since().is_empty(),
        "a package changed, so the program was written again"
    );
    assert_eq!(program.run(&[]).stdout, "3\n");
}

/// A promise about the machine code that differs from the plain build's earns a
/// new answer; one that comes to the same promise does not.
#[test]
fn a_build_that_promised_otherwise_wrote_a_new_answer() {
    for promise in ["--release", "-bounds-check=off"] {
        let program = Program::new(
            &format!("promise-{}", promise.trim_start_matches('-')),
            "package main\n\nfn main() {\n    println(\"{}\", 1 + 2)\n}\n",
        );
        let first = program.build(&[]);
        assert_eq!(first.code, 0, "a plain build of this goes well:\n{first:?}");
        program.age_them();
        let promised = program.build(&[promise]);
        assert_eq!(
            promised.code, 0,
            "a build told `{promise}` goes well:\n{promised:?}"
        );
        assert!(
            !program.grown_since().is_empty(),
            "told `{promise}`, the build kept an answer it did not earn"
        );
    }
}

/// `-bounds-check=auto` is what a debug build does anyway, so a build told it
/// was asked the same question and keeps its answer.
#[test]
fn a_build_told_the_same_promise_another_way_keeps_its_answer() {
    let program = Program::new(
        "promise-spelled-differently",
        "package main\n\nfn main() {\n    println(\"one\")\n}\n",
    );
    let first = program.build(&[]);
    assert_eq!(first.code, 0, "the first build went well:\n{first:?}");
    program.age_them();
    let told = program.build(&["-bounds-check=auto"]);
    assert_eq!(told.code, 0, "the second build went well:\n{told:?}");
    assert_eq!(
        program.grown_since(),
        Vec::<String>::new(),
        "the same promise, spelled another way"
    );
}

#[test]
fn a_program_that_needs_another_library_is_answered_again() {
    let needs = "package main\n\n#[link(name = \"m\")]\nextern \"C\" {\n    fn sqrt(x: f64) -> f64\n}\n\nfn main() {\n    println(\"{}\", sqrt(9.0))\n}\n";
    let program = Program::new("needs-a-library", needs);
    let first = program.build(&[]);
    assert_eq!(first.code, 0, "the first build went well:\n{first:?}");
    program.age_them();
    assert!(
        program.build(&[]).code == 0 && program.grown_since().is_empty(),
        "nothing changed"
    );
    let plain = "package main\n\nfn main() {\n    println(\"{}\", 3)\n}\n";
    program.write(plain);
    let second = program.build(&[]);
    assert_eq!(second.code, 0, "the rebuild went well:\n{second:?}");
    assert!(
        !program.grown_since().is_empty(),
        "the program stopped needing a library, so the link line changed"
    );
}

#[test]
fn a_program_that_cannot_be_read_still_says_so_over_a_key() {
    let program = Program::new("broken-after-a-key", FIRST);
    program.build(&[]);
    program.write("package main\n\nfn main() {\n    return nothing()\n}\n");
    let build = program.build(&[]);
    assert_ne!(build.code, 0, "a program that cannot be read fails");
    assert!(
        build.stderr.contains("error["),
        "and says what is wrong: {}",
        build.stderr
    );
    program.write(FIRST);
    let whole = program.build(&[]);
    assert_eq!(whole.code, 0, "the program is whole again:\n{whole:?}");
    assert_eq!(program.run(&[]).stdout, "one\n");
}

#[test]
fn deleting_the_cache_directory_changes_what_a_program_can_see_nothing() {
    let program = Program::new("cache-deleted", FIRST);
    program.build(&[]);
    let ran = program.run(&[]);
    assert_eq!(ran.stdout, "one\n");
    std::fs::remove_dir_all(&program.out).expect("the cache directory is deletable");
    let after = program.build(&[]);
    assert_eq!(after.code, 0, "the build goes on without it:\n{after:?}");
    assert_eq!(program.run(&[]).stdout, "one\n");
}

/// A build that was told where to put its answer still puts it there, whether
/// it wrote the machine code or kept it.
#[test]
fn a_build_told_where_to_put_its_answer_puts_it_there_both_times() {
    let program = Program::new("named-answer", FIRST);
    let named = program.home.join("elsewhere");
    let first = program.build(&["-o", named.to_str().unwrap()]);
    assert_eq!(first.code, 0, "the first build went well:\n{first:?}");
    assert!(named.is_file(), "the first build left it there");
    let second = program.build(&["-o", named.to_str().unwrap()]);
    assert_eq!(second.code, 0, "the second build went well:\n{second:?}");
    assert!(named.is_file(), "and so did the one that reused");
}

/// A test run builds the program once, into one object every test links beside.
/// That object is the expensive part of a run, and a run that changed nothing
/// keeps it: the tests are still compiled and linked and run alone, and still
/// say the same thing.
#[test]
fn a_test_run_that_changed_nothing_keeps_the_object_it_built() {
    let source = "package main\n\n#[test]\nfn counts() {\n    total := 0\n    for x in [1, 2, 3] {\n        total += x\n    }\n    assert_always(total == 6)\n}\n\n#[test]\nfn adds() {\n    assert_always(1 + 2 == 3)\n}\n";
    let program = Program::new("test-run", source);
    let first = program.test_(&[]);
    assert_eq!(first.code, 0, "both tests pass:\n{first:?}");
    assert!(
        first.stdout.contains("2 passed"),
        "the run says what it ran: {:?}",
        first.stdout
    );
    let shared = program.out.join("program-harness.o");
    let entry = program.out.join("program-counts");
    program.age(&shared);
    program.age(&entry);
    let second = program.test_(&[]);
    assert_eq!(second.code, 0, "the second run went well:\n{second:?}");
    assert_eq!(
        second.stdout, first.stdout,
        "the same tests, said the same way"
    );
    assert_eq!(
        program.mtime_of(&shared),
        OLD,
        "the object the tests link beside was kept, not written again"
    );
    assert_eq!(
        program.mtime_of(&entry),
        OLD,
        "so was the executable that holds one test's call into it"
    );
    program.write(&source.replacen("total == 6", "total == 7", 1));
    let third = program.test_(&[]);
    assert_ne!(
        third.code, 0,
        "a test that changed its mind is a failing test"
    );
    assert!(
        third.stdout.contains("1 passed"),
        "and the run still ran both: {:?}",
        third.stdout
    );
}

/// `--emit` asks for the file itself, which a build can only hand over by
/// writing the module again.
#[test]
fn a_build_that_was_asked_for_the_object_writes_the_object() {
    let program = Program::new("asked-for-the-object", FIRST);
    program.build(&[]);
    program.age_them();
    let asked = program.home.join("asked.o");
    let build = program.build(&["--emit=obj", "-o", asked.to_str().unwrap()]);
    assert_eq!(build.code, 0, "the build went well:\n{build:?}");
    assert!(asked.is_file(), "the object is where it was asked for");
    let ir = program.home.join("asked.ll");
    let build = program.build(&["--emit=llvm-ir", "-o", ir.to_str().unwrap()]);
    assert_eq!(build.code, 0, "the build went well:\n{build:?}");
    assert!(
        program.text_of(&ir).contains("define"),
        "the module is text as asked"
    );
}

fn long_ago() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(60)
}
