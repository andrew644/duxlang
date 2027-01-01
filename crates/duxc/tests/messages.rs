use std::path::{Path, PathBuf};
use std::process::Command;

const EXAMPLE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../example");
const STD_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../std");
const TESTSRC_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/testsrc");
const SCRATCH_DIR: &str = env!("CARGO_TARGET_TMPDIR");

fn duxc(args: &[&str]) -> (String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .args(args)
        .output()
        .expect("duxc is runnable");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn dux_files(dir: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![PathBuf::from(dir)];
    while let Some(directory) = stack.pop() {
        for entry in std::fs::read_dir(&directory).expect("directory is readable") {
            let path = entry.expect("readable entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "dux") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Nothing a person is shown may lean on the compiler's own shorthand: no
/// milestone number, no design-decision number, no section mark pointing into
/// a document they have never opened.
fn says_it_in_shorthand(what: &str, stdout: &str, stderr: &str) {
    let mut offenders = Vec::new();
    for line in stdout
        .lines()
        .chain(stderr.lines())
        .filter(|line| !line.trim().is_empty())
    {
        if let Some(shorthand) = dux_diag::internal_shorthand(line) {
            offenders.push(format!("`{shorthand}` in {line}"));
        }
    }
    assert!(
        offenders.is_empty(),
        "{what} says it in shorthand:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_help_message_is_written_for_someone_who_has_never_seen_dux() {
    for args in [vec!["--help"], vec!["help"], vec![]] {
        let (stdout, stderr) = duxc(&args);
        says_it_in_shorthand(&format!("`duxc {}`", args.join(" ")), &stdout, &stderr);
        assert!(
            stdout.contains("USAGE") || stderr.contains("USAGE"),
            "`duxc {}` should answer with the usage: {stdout}{stderr}",
            args.join(" ")
        );
    }
}

#[test]
fn every_program_in_the_repository_is_answered_in_plain_words() {
    let home = Path::new(SCRATCH_DIR).join("said");
    std::fs::create_dir_all(&home).expect("the scratch directory is creatable");
    for dir in [EXAMPLE_DIR, STD_DIR, TESTSRC_DIR] {
        for file in dux_files(dir) {
            let (stdout, stderr) = duxc(&[
                "check",
                file.to_str().unwrap(),
                "--out-dir",
                home.to_str().unwrap(),
            ]);
            says_it_in_shorthand(
                &format!("`duxc check {}`", file.display()),
                &stdout,
                &stderr,
            );
        }
    }
}

/// A program asking for something this compiler cannot compile, a conversion
/// that loses something and a name that is not there: each answered in words
/// the programmer can act on, and each naming the thing that went wrong.
#[test]
fn a_gap_in_the_compiler_says_so_in_words_that_need_no_glossary() {
    let dir = Path::new(SCRATCH_DIR).join("gap-messages");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    let cases = [
        (
            "ranged_positions.dux",
            "package main\n\nfn main() {\n    for i, v in 0..3 {\n        print($\"{i}\")\n    }\n}\n",
            "positions belong to arrays",
        ),
        (
            "deferred_assignment.dux",
            "package main\n\nfn main() {\n    x := 1\n    defer x = 3\n}\n",
            "deferring anything but a call",
        ),
        (
            "lossy.dux",
            "package main\n\nfn main() {\n    n: i32 = 5\n    big: i64 = 9\n    n = big\n}\n",
            "does not fit",
        ),
        (
            "missing_name.dux",
            "package main\n\nfn main() { nope() }\n",
            "cannot find `nope`",
        ),
    ];
    for (name, source, needle) in cases {
        // One program to a directory: a build reads everything beside it, and
        // these are not one program.
        let stem = name.trim_end_matches(".dux");
        std::fs::create_dir_all(dir.join(stem)).expect("a directory per program");
        let file = dir.join(stem).join(name);
        std::fs::write(&file, source).expect("program is written");
        let (stdout, stderr) = duxc(&["build", file.to_str().unwrap()]);
        says_it_in_shorthand(&format!("`duxc build {name}`"), &stdout, &stderr);
        assert!(
            stderr.contains(needle),
            "{name} should say {needle:?}:\n{stderr}"
        );
    }
}
