use dux_diag::{code, Diagnostic, Severity};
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
