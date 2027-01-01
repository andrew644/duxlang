//! What a build has to build again.
//!
//! An object file is the answer to a question: this text, built by this
//! compiler, with these promises about the machine it runs on. When the answer
//! is already in the cache directory and nothing about the question has
//! changed, the build keeps it (D56). When anything that reaches machine code
//! has changed, the key changes with it and the object is written again.
//!
//! A build that cannot read the key gets no say: it builds everything, which is
//! what every build did before there were keys.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The shape of a key file. A build reading a key written in another shape
/// treats it as no key at all, so an upgrade cannot inherit an answer it would
/// not have given.
const SHAPE: &str = "dux-key-1";

/// Everything a built object is the answer to.
#[derive(Clone, Debug)]
pub struct BuildKey {
    text: String,
    /// Where this build's keys live. The compiler's own version is part of the
    /// directory name, so a build after an upgrade starts clean rather than
    /// trusting an object another `duxc` wrote.
    home: PathBuf,
}

impl BuildKey {
    /// Take the measure of a build: the text of every file it read, the
    /// promises it made about the machine code it writes, what it will hand the
    /// linker, and the compiler doing it.
    pub fn of(
        sources: &dux_source::SourceMap,
        entry: &Path,
        out_dir: &Path,
        options: &dux_codegen::Options,
        linker: &str,
        link: &[String],
    ) -> BuildKey {
        let mut digest = measure();
        tell(&mut digest, SHAPE);
        tell(&mut digest, env!("CARGO_PKG_VERSION"));
        tell(&mut digest, &compiler_measured());
        tell(&mut digest, &display(entry));
        for file in sources.files() {
            tell(&mut digest, sources.name_of(file));
            tell(&mut digest, sources.text_of(file));
        }
        tell(&mut digest, &format!("{:?}", options.opt_level));
        tell(&mut digest, &format!("{}", options.debug_allocator));
        tell(&mut digest, &format!("{}", options.bounds_checks));
        tell(
            &mut digest,
            options.target.as_deref().unwrap_or("this machine"),
        );
        for name in &options.keep {
            tell(&mut digest, name);
        }
        for name in &options.harness {
            tell(&mut digest, name);
        }
        for path in &options.bitcode {
            tell_file(&mut digest, path);
        }
        tell(&mut digest, linker);
        for argument in link {
            tell(&mut digest, argument);
        }
        BuildKey {
            text: sealed(digest),
            home: key_home(out_dir),
        }
    }

    /// Where the key of the object built under this name is kept.
    pub fn file_in(&self, stem: &str) -> PathBuf {
        self.home.join(format!("{stem}.dux-key"))
    }

    /// Whether the answer written before is this answer. A key that cannot be
    /// read, or was written by another compiler, or is not the shape this build
    /// writes, says no.
    pub fn is_the_answer_already(&self, at: &Path) -> bool {
        let written = match std::fs::read_to_string(at) {
            Ok(text) => text,
            Err(_) => return false,
        };
        let mut lines = written.lines();
        lines.next() == Some(SHAPE)
            && lines.next() == Some(compiler_measured().as_str())
            && lines.next() == Some(self.text.as_str())
            && lines.next().is_none()
    }

    /// Write down the answer this build gave, so the next one can know it. A
    /// key that cannot be written costs the next build a rebuild, which is the
    /// worst a cache directory on a stubborn filesystem can do.
    pub fn store(&self, at: &Path) {
        let text = format!("{SHAPE}\n{}\n{}\n", compiler_measured(), self.text);
        let _ = std::fs::create_dir_all(&self.home);
        let _ = std::fs::write(at, text);
    }
}

/// The keys of this compiler's builds live together, away from any an earlier
/// version wrote.
fn key_home(out_dir: &Path) -> PathBuf {
    out_dir.join(env!("CARGO_PKG_VERSION"))
}

/// Which compiler is asking. A rebuilt one is a different answer machine even
/// when its version number says nothing has changed, so the file it lives in is
/// measured rather than trusted.
pub(crate) fn compiler_measured() -> String {
    let itself = match std::env::current_exe() {
        Ok(path) => path,
        Err(_) => return "an unknown compiler".to_string(),
    };
    match std::fs::metadata(&itself) {
        Ok(measured) => {
            let when = measured
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("{} {} {when}", display(&itself), measured.len())
        }
        Err(_) => display(&itself),
    }
}

/// Start the measure of a question. Every piece is told to it on its own, so
/// two different questions cannot come to the same measure by running their
/// pieces together.
pub(crate) fn measure() -> Sha256 {
    Sha256::new()
}

/// Finish the measure.
pub(crate) fn sealed(digest: Sha256) -> String {
    format!("{:x}", digest.finalize())
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

/// Tell the measure one piece of the question. Every piece is followed by a
/// byte no piece can end with, so two different questions cannot come to the
/// same measure by running their pieces together.
pub(crate) fn tell(digest: &mut Sha256, piece: &str) {
    digest.update(piece.as_bytes());
    digest.update([0]);
}

/// A file the build hands to the machine: the bitcode of a C translation unit,
/// whose contents are the header's and change with it.
pub(crate) fn tell_file(digest: &mut Sha256, path: &Path) {
    match std::fs::read(path) {
        Ok(bytes) => {
            digest.update(bytes);
            digest.update([0]);
        }
        Err(_) => tell(digest, &display(path)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dux_source::SourceMap;

    fn map(named: &[(&str, &str)]) -> SourceMap {
        let mut sources = SourceMap::new();
        for (name, text) in named {
            sources.add(*name, *text);
        }
        sources
    }

    fn key_of(sources: &SourceMap, options: &dux_codegen::Options) -> BuildKey {
        BuildKey::of(
            sources,
            Path::new("/home/a/main.dux"),
            Path::new("/home/a/.dux-cache"),
            options,
            "clang",
            &[],
        )
    }

    #[test]
    fn the_same_question_has_the_same_key() {
        let sources = map(&[("/home/a/main.dux", "package main\n")]);
        assert_eq!(
            key_of(&sources, &Default::default()).text,
            key_of(&sources, &Default::default()).text
        );
    }

    #[test]
    fn text_that_changed_is_a_different_question() {
        let before = map(&[("/home/a/main.dux", "package main\nfn main() { }\n")]);
        let after = map(&[("/home/a/main.dux", "package main\nfn main() { }\n// note\n")]);
        assert_ne!(
            key_of(&before, &Default::default()).text,
            key_of(&after, &Default::default()).text
        );
    }

    /// `auto` follows the build, so a promise spelled `auto` and one spelled
    /// nothing come to the same key: the key holds the promises that were made,
    /// not the words the user chose to make them.
    #[test]
    fn the_same_promise_spelled_another_way_is_the_same_question() {
        let sources = map(&[("/home/a/main.dux", "package main\n")]);
        assert_eq!(
            key_of(&sources, &dux_codegen::Options::default()).text,
            key_of(
                &sources,
                &dux_codegen::Options {
                    bounds_checks: true,
                    ..dux_codegen::Options::default()
                }
            )
            .text
        );
    }

    #[test]
    fn a_file_that_moves_is_a_different_question() {
        let here = map(&[("/home/a/main.dux", "package main\n")]);
        let there = map(&[("/home/b/main.dux", "package main\n")]);
        assert_ne!(
            key_of(&here, &Default::default()).text,
            key_of(&there, &Default::default()).text
        );
    }

    #[test]
    fn two_files_that_swap_their_text_are_a_different_question() {
        let one = map(&[("a.dux", "one"), ("b.dux", "two")]);
        let other = map(&[("a.dux", "two"), ("b.dux", "one")]);
        assert_ne!(
            key_of(&one, &Default::default()).text,
            key_of(&other, &Default::default()).text
        );
    }

    #[test]
    fn pieces_are_not_run_together() {
        let one = map(&[("a.dux", "one\0two")]);
        let other = map(&[("a.dux", "onetwo")]);
        assert_ne!(
            key_of(&one, &Default::default()).text,
            key_of(&other, &Default::default()).text
        );
    }

    #[test]
    fn every_promise_about_the_machine_code_is_in_the_key() {
        let sources = map(&[("/home/a/main.dux", "package main\n")]);
        let asked = |change: &dyn Fn(&mut dux_codegen::Options)| {
            let mut options = dux_codegen::Options::default();
            change(&mut options);
            key_of(&sources, &options).text
        };
        let plain = asked(&|_| {});
        let changed: Vec<String> = [
            (Box::new(|o: &mut dux_codegen::Options| o.debug_allocator = false)
                as Box<dyn Fn(&mut _)>),
            Box::new(|o: &mut dux_codegen::Options| o.bounds_checks = false),
            Box::new(|o: &mut dux_codegen::Options| o.target = Some("wasm32".into())),
            Box::new(|o: &mut dux_codegen::Options| o.keep = vec!["keep".into()]),
            Box::new(|o: &mut dux_codegen::Options| o.harness = vec!["dux.test.one".into()]),
            Box::new(|o: &mut dux_codegen::Options| o.bitcode = vec![PathBuf::from("/tmp/one.bc")]),
            Box::new(|o: &mut dux_codegen::Options| o.opt_level = dux_codegen::OptLevel::Balanced),
        ]
        .into_iter()
        .map(|change| asked(&*change))
        .collect();
        for key in &changed {
            assert_ne!(&plain, key, "a build that promised otherwise reused");
        }
        for (first, second) in changed.iter().zip(changed.iter().skip(1)) {
            assert_ne!(first, second, "two promises came to the same key");
        }
    }

    #[test]
    fn what_the_linker_is_handed_is_in_the_key() {
        let sources = map(&[("/home/a/main.dux", "package main\n")]);
        let plain = key_of(&sources, &Default::default());
        let with_a_library = BuildKey::of(
            &sources,
            Path::new("/home/a/main.dux"),
            Path::new("/home/a/.dux-cache"),
            &Default::default(),
            "clang",
            &["-lm".to_string()],
        );
        assert_ne!(plain.text, with_a_library.text);
    }

    #[test]
    fn a_key_is_read_back_only_as_the_answer_it_is() {
        let home = std::env::temp_dir().join("dux-key-read-back");
        let _ = std::fs::remove_dir_all(&home);
        let sources = map(&[("/home/a/main.dux", "package main\n")]);
        let key = BuildKey::of(
            &sources,
            Path::new("/home/a/main.dux"),
            &home,
            &Default::default(),
            "clang",
            &[],
        );
        let at = key.file_in("main");
        assert!(!key.is_the_answer_already(&at), "no key yet");
        key.store(&at);
        assert!(key.is_the_answer_already(&at), "the same answer");
        assert!(
            !BuildKey::of(
                &map(&[("/home/a/main.dux", "package main\nfn main() { }\n")]),
                Path::new("/home/a/main.dux"),
                &home,
                &Default::default(),
                "clang",
                &[],
            )
            .is_the_answer_already(&at),
            "a different question is not the same answer"
        );
        std::fs::write(&at, "dux-key-0\nwhatever\n").expect("a key can be written");
        assert!(
            !key.is_the_answer_already(&at),
            "a key of another shape is no key at all"
        );
        std::fs::write(&at, format!("dux-key-1\nanother compiler\n{}\n", key.text))
            .expect("a key can be written");
        assert!(
            !key.is_the_answer_already(&at),
            "a key another compiler wrote is no key at all"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn keys_live_where_this_version_of_the_compiler_keeps_them() {
        let sources = map(&[("/home/a/main.dux", "package main\n")]);
        let key = key_of(&sources, &Default::default());
        assert_eq!(
            key.file_in("main"),
            PathBuf::from("/home/a/.dux-cache")
                .join(env!("CARGO_PKG_VERSION"))
                .join("main.dux-key")
        );
    }
}
