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
