//! What a front end said, kept for the next time it is asked the same thing.
//!
//! The report a program earns is the shape of its text: the same text, under the
//! same roots, read by the same compiler, is reported in the same words in the
//! same order. D56's third rule says an unchanged program is reported as it was
//! reported, so this file keeps the words themselves rather than something
//! rendered again from a description of them: a replay cannot differ in a comma
//! from the build it stands in for.
//!
//! A program whose front end read something this measure cannot see — the header
//! a `c_import` names, or what `pkg-config` answers for a `[cdeps]` — is not
//! remembered at all. Being slow is better than being wrong.

use crate::key;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The shape of a stored report. Another shape is no report at all, so an
/// upgrade cannot inherit words it would not have said.
const SHAPE: &str = "dux-said-1";

/// What a front end said about a program, and whether it said it this time.
#[derive(Clone, Debug)]
pub struct Saying {
    /// Nothing stood in the way of the program.
    pub whole: bool,
    /// The words, in the order they were said, each on a line of its own.
    pub report: String,
    /// The package the entry file wrote.
    pub package: String,
    /// The functions the program holds.
    pub functions: usize,
    /// The warnings it earned.
    pub warnings: usize,
    /// What a link of this program is handed.
    pub link: Vec<String>,
    /// Where the next build looks for this.
    home: PathBuf,
    /// The measure this was said under.
    measure: String,
}

impl Saying {
    /// The measure of a front end's question: the text of every file the walk
    /// found and of the entry file itself, the places it was told to look, the
    /// manifest it will read, which verb is asking, and which compiler is
    /// asking. Nothing a build can be told that does not reach the words is in
    /// it: `-O2` changes an object file, not a report.
    pub fn measure(
        sources: &dux_source::SourceMap,
        entry: &Path,
        deps: &[PathBuf],
        verb: &str,
        manifest: Option<&Path>,
    ) -> String {
        let mut digest = key::measure();
        key::tell(&mut digest, SHAPE);
        key::tell(&mut digest, verb);
        key::tell(&mut digest, env!("CARGO_PKG_VERSION"));
        key::tell(&mut digest, &key::compiler_measured());
        key::tell(&mut digest, &entry.display().to_string());
        for dep in deps {
            key::tell(&mut digest, &dep.display().to_string());
        }
        match manifest {
            Some(at) => {
                key::tell(&mut digest, "dux.mod");
                key::tell_file(&mut digest, at);
            }
            None => key::tell(&mut digest, "no dux.mod"),
        }
        for file in sources.files() {
            key::tell(&mut digest, sources.name_of(file));
            key::tell(&mut digest, sources.text_of(file));
        }
        key::sealed(digest)
    }

    /// The words a front end said, written out of the diagnostics it said them
    /// from. Everything the caller of a remembered answer needs is here: whether
    /// the program was whole, what it was told, and the counts `duxc check`
    /// reads out when all went well.
    pub fn of(
        sources: &dux_source::SourceMap,
        diagnostics: &[dux_diag::Diagnostic],
        package: &str,
        functions: usize,
        link: Vec<String>,
        measure: String,
        out_dir: &Path,
    ) -> Saying {
        let mut report: Vec<u8> = Vec::new();
        for diagnostic in diagnostics {
            let _ = writeln!(report, "{}", dux_diag::render(sources, diagnostic));
        }
        Saying {
            whole: !dux_diag::has_errors(diagnostics),
            report: String::from_utf8_lossy(&report).into_owned(),
            package: package.to_string(),
            functions,
            warnings: diagnostics
                .iter()
                .filter(|d| d.severity == dux_diag::Severity::Warning)
                .count(),
            link,
            home: out_dir.join(env!("CARGO_PKG_VERSION")),
            measure,
        }
    }

    /// Where the words about a program built under this name are kept.
    pub fn file_in(out_dir: &Path, stem: &str, verb: &str) -> PathBuf {
        out_dir
            .join(env!("CARGO_PKG_VERSION"))
            .join(format!("{stem}.{verb}.dux-said"))
    }

    /// The words written under a measure, if they are still there and still
    /// this compiler's and still this shape.
    pub fn read(at: &Path, measure: &str, out_dir: &Path) -> Option<Saying> {
        let written = std::fs::read_to_string(at).ok()?;
        let mut lines = written.lines();
        let mut next = || lines.next();
        if next()? != SHAPE {
            return None;
        }
        if next()? != key::compiler_measured().as_str() {
            return None;
        }
        if next()? != measure {
            return None;
        }
        let whole = match next()? {
            "whole" => true,
            "broken" => false,
            _ => return None,
        };
        let functions = next()?.parse().ok()?;
        let warnings = next()?.parse().ok()?;
        let package = next()?.to_string();
        let count: usize = next()?.parse().ok()?;
        let mut link = Vec::with_capacity(count);
        for _ in 0..count {
            link.push(next()?.to_string());
        }
        // Whatever is left is what was said, kept as it was written.
        let report = lines.map(|line| format!("{line}\n")).collect::<String>();
        Some(Saying {
            whole,
            report,
            package,
            functions,
            warnings,
            link,
            home: out_dir.join(env!("CARGO_PKG_VERSION")),
            measure: measure.to_string(),
        })
    }

    /// Write the words down for the next build. A report that cannot be written
    /// costs the next build the work of saying it again, which is the most a
    /// stubborn cache directory can do.
    pub fn store(&self, at: &Path) {
        let mut text = format!(
            "{SHAPE}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
            key::compiler_measured(),
            self.measure,
            if self.whole { "whole" } else { "broken" },
            self.functions,
            self.warnings,
            self.package,
            self.link.len(),
        );
        for argument in &self.link {
            text.push_str(argument);
            text.push('\n');
        }
        text.push_str(&self.report);
        let _ = std::fs::create_dir_all(&self.home);
        let _ = std::fs::write(at, text);
    }

    /// Say it again, to the same place it was said to.
    pub fn tell(&self, stderr: &mut impl std::io::Write) {
        let _ = write!(stderr, "{}", self.report);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dux_diag::{Diagnostic, Severity};
    use dux_source::SourceMap;

    fn scratch(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!(
            "dux-said-{}-{name}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    fn at(file: dux_source::FileId, mut diagnostic: Diagnostic) -> Diagnostic {
        diagnostic.span = Some(dux_source::Span::new(file, 0, 1));
        diagnostic
    }

    fn saying(out_dir: &Path, measure: &str, whole: bool) -> Saying {
        Saying {
            whole,
            report: "app.dux:1:1: error[E0201]: expected `i64`, found `string`\n    |\n"
                .to_string(),
            package: "app".to_string(),
            functions: 3,
            warnings: 1,
            link: vec!["-lm".to_string()],
            home: out_dir.join(env!("CARGO_PKG_VERSION")),
            measure: measure.to_string(),
        }
    }

    #[test]
    fn words_written_under_a_measure_come_back_under_that_measure() {
        let out = scratch("round");
        let at = Saying::file_in(&out, "app", "check");
        saying(&out, "abc", false).store(&at);
        let back = Saying::read(&at, "abc", &out).expect("the words come back");
        assert!(!back.whole);
        assert_eq!(back.package, "app");
        assert_eq!(back.functions, 3);
        assert_eq!(back.warnings, 1);
        assert_eq!(back.link, vec!["-lm".to_string()]);
        assert_eq!(
            back.report,
            "app.dux:1:1: error[E0201]: expected `i64`, found `string`\n    |\n"
        );
    }

    #[test]
    fn a_different_measure_is_not_the_same_question() {
        let out = scratch("measure");
        let at = Saying::file_in(&out, "app", "check");
        saying(&out, "abc", true).store(&at);
        assert!(Saying::read(&at, "abd", &out).is_none());
    }

    #[test]
    fn a_report_of_another_shape_is_no_report() {
        let out = scratch("shape");
        let at = Saying::file_in(&out, "app", "check");
        saying(&out, "abc", true).store(&at);
        std::fs::write(
            &at,
            "dux-said-0\nwitness\nabc\nwhole\n0\n0\napp\n0\n".to_string(),
        )
        .unwrap();
        assert!(Saying::read(&at, "abc", &out).is_none());
        assert!(Saying::read(&out.join("missing"), "abc", &out).is_none());
    }

    #[test]
    fn a_report_is_written_under_one_name_per_program_and_verb() {
        let out = scratch("names");
        assert_eq!(
            Saying::file_in(&out, "app", "check"),
            out.join(env!("CARGO_PKG_VERSION"))
                .join("app.check.dux-said")
        );
        assert_ne!(
            Saying::file_in(&out, "app", "check"),
            Saying::file_in(&out, "app", "build")
        );
    }

    #[test]
    fn a_program_that_is_whole_and_a_program_that_is_not_are_told_apart() {
        let out = scratch("whole");
        let mut sources = SourceMap::new();
        let file = sources.add("app.dux".to_string(), "fn one() {}".to_string());
        let said = Saying::of(
            &sources,
            &[at(file, Diagnostic::error("E0001", "something broke"))],
            "app",
            7,
            Vec::new(),
            "abc".to_string(),
            &out,
        );
        assert!(!said.whole);
        assert!(said
            .report
            .contains("app.dux:1:1: error[E0001]: something broke"));

        let whole = Saying::of(&sources, &[], "app", 7, Vec::new(), "abc".to_string(), &out);
        assert!(whole.whole);
        assert_eq!(whole.functions, 7);
        assert!(whole.report.is_empty());
    }

    #[test]
    fn two_different_programs_are_measured_apart() {
        let out = scratch("measure-two");
        let home = out.join("src");
        std::fs::create_dir_all(&home).unwrap();
        let entry = home.join("app.dux");
        std::fs::write(&entry, "fn one() {}").unwrap();

        let mut one = SourceMap::new();
        one.add("app.dux".to_string(), "fn one() {}".to_string());
        let mut other = SourceMap::new();
        other.add("app.dux".to_string(), "fn one() { x }".to_string());

        let first = Saying::measure(&one, &entry, &[], "check", None);
        let second = Saying::measure(&other, &entry, &[], "check", None);
        assert_ne!(first, second);
        assert_eq!(first, Saying::measure(&one, &entry, &[], "check", None));
        assert_ne!(
            first,
            Saying::measure(&one, &entry, &[], "build", None),
            "the words a check says and the words a build says are not the same question"
        );
        assert_ne!(
            first,
            Saying::measure(&one, &entry, &[home.clone()], "check", None),
            "being told to look somewhere else is a different question"
        );

        let mod_file = home.join("dux.mod");
        std::fs::write(&mod_file, "[package]\nname = \"app\"\n").unwrap();
        assert_ne!(
            first,
            Saying::measure(&one, &entry, &[], "check", Some(&mod_file)),
            "a manifest is part of what the front end reads"
        );
    }
}
