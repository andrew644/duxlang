//! Which words a file reached, and the package each one stands for.
//!
//! A binding belongs to the file that wrote it (D53): `import ledger as book`
//! says how one file reaches the ledger, and no other file reads that word.
//! Every name in the tree carries the span it was written at and a span carries
//! its file, so what a name reaches is read here at the name itself.

use dux_source::{FileId, Span};
use std::collections::BTreeMap;

/// The word a package answers to: the last piece of its name. `std.strings` is
/// reached as `strings` by an import that wrote no other word, and it reaches
/// its own members the same way.
pub fn own_word(package: &str) -> &str {
    package.rsplit('.').next().unwrap_or(package)
}

/// What a build's packages are called, and what each of its files wrote.
#[derive(Clone, Default, Debug)]
pub struct Imports {
    /// Every package the build holds, by the word it answers to. A word in
    /// here is a package, which is what tells a package a file never imported
    /// from a name that does not exist anywhere.
    held: BTreeMap<String, String>,
    /// Per file: the words it wrote and the package each stands for.
    written: BTreeMap<u32, Vec<(String, String)>>,
    /// Per file: the package the file belongs to, and the word that package's
    /// names are filed under. A program's own package is filed under nothing —
    /// its declarations are the top of the program — and every other package
    /// arrives as a namespace under its own word.
    home: BTreeMap<u32, (String, String)>,
    /// Packages filed under a word other than the one they answer to. Two
    /// packages whose names end alike answer to one word, and an import that
    /// wrote another word for one of them is how they are told apart: that
    /// word is where the aliased package's names are filed, and every file
    /// reaches it there, however it wrote the word.
    filed: BTreeMap<String, String>,
}

impl Imports {
    /// The build holds `package`, so its word means a package.
    pub fn hold(&mut self, package: &str) {
        self.held
            .insert(own_word(package).to_string(), package.to_string());
    }

    /// A word of this build answers to a namespace the program declares
    /// itself — a `c_import` namespace, which is a header spoken in Dux
    /// rather than a package — so it is not a package word anywhere.
    pub fn aside(&mut self, word: &str) {
        self.held.remove(word);
    }

    /// The file `file` wrote `word` for `package`.
    pub fn write(&mut self, file: FileId, word: &str, package: &str) {
        let words = self.written.entry(file.0).or_default();
        if !words.iter().any(|(bound, _)| bound == word) {
            words.push((word.to_string(), package.to_string()));
        }
    }

    /// The file `file` belongs to `package`, whose names are filed under
    /// `filed_under` — its own word, or nothing at all for the package the
    /// program is built from.
    pub fn home_of(&mut self, file: FileId, package: &str, filed_under: &str) {
        self.home.insert(
            file.0,
            (own_word(package).to_string(), filed_under.to_string()),
        );
    }

    /// Whether this table knows the file `at`: a file it never heard of is
    /// nobody's business and is left as it was written.
    pub fn speaks(&self, at: Span) -> bool {
        self.home.contains_key(&at.file.0) || self.written.contains_key(&at.file.0)
    }

    /// The package the file standing at `at` bound `word` to.
    pub fn package_of(&self, at: Span, word: &str) -> Option<&str> {
        self.written
            .get(&at.file.0)?
            .iter()
            .find(|(bound, _)| bound == word)
            .map(|(_, package)| package.as_str())
    }

    /// Whether the file at `at` may say `word` for a package: it wrote that
    /// word itself, or the word is the package the file lives in.
    pub fn reaches(&self, at: Span, word: &str) -> bool {
        if self.package_of(at, word).is_some() {
            return true;
        }
        self.home
            .get(&at.file.0)
            .is_some_and(|(own, _)| own == word)
    }

    /// The build files `package` under `word` rather than under the word it
    /// answers to. The driver settles this once per package, when it knows
    /// every word every import wrote.
    pub fn filed_as(&mut self, package: &str, word: &str) {
        self.filed
            .insert(package.to_string(), word.to_string());
    }

    /// The word `package`'s names are filed under: the word an import wrote
    /// when two packages answer to the same one, and otherwise the word the
    /// package answers to.
    pub fn filed_word(&self, package: &str) -> String {
        self.filed
            .get(package)
            .cloned()
            .unwrap_or_else(|| own_word(package).to_string())
    }

    /// What a name written `word` at `at` is filed under, when `word` is one of
    /// this file's package words and not already the right one. An empty answer
    /// means the file's own package, whose names are not filed under a word.
    pub fn settled(&self, at: Span, word: &str) -> Option<String> {
        let found = match self.home.get(&at.file.0) {
            Some((own, filed_under)) if own == word => filed_under.clone(),
            _ => self.filed_word(self.package_of(at, word)?),
        };
        (found != word).then_some(found)
    }

    /// The whole name of the package a word answers to, for the message that
    /// says what to write.
    pub fn name_of(&self, word: &str) -> Option<&str> {
        self.held.get(word).map(|name| name.as_str())
    }

    /// Every package word the build holds, for the hint that guesses what a
    /// misspelled name was reaching for.
    pub fn words(&self) -> impl Iterator<Item = &str> {
        self.held.keys().map(|word| word.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(file: u32) -> Span {
        Span::new(FileId(file), 0, 4)
    }

    #[test]
    fn a_package_answers_to_the_last_piece_of_its_name() {
        assert_eq!(own_word("std.strings"), "strings");
        assert_eq!(own_word("ledger"), "ledger");
    }

    #[test]
    fn a_file_reaches_the_word_it_wrote_and_its_own() {
        let mut reaches = Imports::default();
        reaches.hold("std.strings");
        reaches.write(FileId(0), "strings", "std.strings");
        reaches.home_of(FileId(1), "game", "game");
        assert!(reaches.reaches(at(0), "strings"));
        assert!(!reaches.reaches(at(1), "strings"));
        assert!(reaches.reaches(at(1), "game"));
    }

    #[test]
    fn a_word_written_shorter_settles_to_the_package_it_reached() {
        let mut reaches = Imports::default();
        reaches.hold("std.strings");
        reaches.write(FileId(0), "s", "std.strings");
        assert_eq!(
            reaches.settled(at(0), "s").as_deref(),
            Some("strings"),
            "the file says `s` and the program files the name under `strings`"
        );
        assert_eq!(
            reaches.settled(at(0), "strings"),
            None,
            "a word that already says the package is written as it stands"
        );
    }

    #[test]
    fn a_package_naming_itself_settles_to_where_it_lives() {
        let mut reaches = Imports::default();
        reaches.home_of(FileId(0), "main", "");
        reaches.home_of(FileId(1), "std.strings", "strings");
        assert_eq!(
            reaches.settled(at(0), "main").as_deref(),
            Some(""),
            "the program's own package is the top of the program, so it files nothing"
        );
        assert_eq!(
            reaches.settled(at(1), "strings"),
            None,
            "a package reaching its own members says its own word, which is where they are"
        );
    }

    #[test]
    fn two_packages_alike_are_told_apart_by_the_word_an_import_wrote() {
        let mut reaches = Imports::default();
        reaches.hold("north.overlay");
        reaches.hold("south.overlay");
        reaches.filed_as("north.overlay", "face");
        reaches.write(FileId(0), "face", "north.overlay");
        reaches.write(FileId(0), "overlay", "south.overlay");
        assert_eq!(
            reaches.settled(at(0), "face"),
            None,
            "`face` already says where `north.overlay` is filed; nothing to settle"
        );
        assert_eq!(
            reaches.settled(at(0), "overlay"),
            None,
            "`overlay` is `south.overlay`, which keeps its own word"
        );
        reaches.write(FileId(1), "look", "north.overlay");
        assert_eq!(
            reaches.settled(at(1), "look").as_deref(),
            Some("face"),
            "a file that wrote a third word still reaches the one word it is filed under"
        );
    }

    #[test]
    fn a_word_a_header_lends_is_not_a_package_word() {
        let mut reaches = Imports::default();
        reaches.hold("std.time");
        reaches.aside("time");
        assert_eq!(reaches.name_of("time"), None);
        assert!(!reaches.speaks(at(0)), "nothing was written in that file");
    }

    #[test]
    fn a_word_another_file_wrote_is_not_reached_here() {
        let mut reaches = Imports::default();
        reaches.hold("ledger");
        reaches.write(FileId(0), "book", "ledger");
        assert_eq!(reaches.package_of(at(1), "book"), None);
        assert!(!reaches.reaches(at(1), "book"));
        assert_eq!(
            reaches.settled(at(1), "book"),
            None,
            "nothing settles a word this file never wrote"
        );
        assert_eq!(
            reaches.name_of("book"),
            None,
            "no package answers to `book`"
        );
        assert_eq!(reaches.name_of("ledger"), Some("ledger"));
    }
}
