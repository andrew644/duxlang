use dux_diag::{code, Severity};
use dux_driver::analyze;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A directory of `.dux` files that disappears when the test is done with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(files: &[&str]) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "dux-read-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for name in files {
            std::fs::write(dir.join(name), "package main\n\nfn main() {}\n").unwrap();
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

fn told(files: &[&str], named: &str) -> Vec<String> {
    let scratch = Scratch::new(files);
    let failure = analyze(&scratch.entry(named)).unwrap_err();
    failure
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| {
            let mut text = diagnostic.message.clone();
            for extra in [diagnostic.note.as_deref(), diagnostic.help.as_deref()]
                .into_iter()
                .flatten()
            {
                text.push(' ');
                text.push_str(extra);
            }
            text
        })
        .collect()
}

/// A directory whose files each hold a different complaint. Every file sits
/// under the build's own directory, so every file is heard from.
fn complaining(files: &[(&str, &str)]) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!(
        "dux-order-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let told = match analyze(&dir.join("main.dux")) {
        Ok(analyzed) => analyzed.diagnostics,
        Err(failure) => failure.diagnostics,
    };
    let _ = std::fs::remove_dir_all(&dir);
    told.iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message.clone())
        .collect()
}

/// The files of a build are parsed on more than one thread. Which one finishes
/// first cannot reach the report: the complaints come in the order the walk
/// found the files, exactly as they did when one thread read them all.
#[test]
fn files_that_all_complain_are_reported_in_walk_order() {
    fn complains_over(word: &str) -> String {
        format!(
            "package main

fn broken() {{
    {word}
}}
"
        )
    }
    let told = complaining(&[
        (
            "main.dux",
            "package main

fn main() {}
",
        ),
        ("c_third.dux", &complains_over("charlie")),
        ("a_first.dux", &complains_over("alpha")),
        ("b_second.dux", &complains_over("bravo")),
    ]);
    let said = told.join("\n");
    let where_said: Vec<usize> = ["alpha", "bravo", "charlie"]
        .into_iter()
        .map(|word| {
            said.find(word)
                .unwrap_or_else(|| panic!("no complaint about {word}: {told:?}"))
        })
        .collect();
    assert!(
        where_said.windows(2).all(|pair| pair[0] < pair[1]),
        "the complaints came in the wrong order: {told:?}"
    );
}

#[test]
fn a_file_one_key_away_is_answered_with_the_file_that_is_there() {
    let told = told(&["counter.dux"], "counter2.dux");
    assert_eq!(told.len(), 1);
    assert!(told[0].contains("`counter.dux` is written"), "{told:?}");
}

#[test]
fn a_directory_is_named_by_its_main_file() {
    let scratch = Scratch::new(&["app.dux"]);
    let failure = analyze(&scratch.0).unwrap_err();
    let diagnostic = &failure.diagnostics[0];
    assert_eq!(diagnostic.code, code::SOURCE_IO);
    assert!(
        diagnostic.message.contains("holds no `main.dux`"),
        "{}",
        diagnostic.message
    );
    assert!(
        diagnostic
            .help
            .as_deref()
            .unwrap_or("")
            .contains("main.dux"),
        "{:?}",
        diagnostic.help
    );
}

#[test]
fn a_short_name_is_not_matched_to_whatever_is_beside_it() {
    let told = told(&["counter.dux"], "q.dux");
    assert!(!told[0].contains("is written where it looked"), "{told:?}");
}
