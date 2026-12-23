use dux_source::{SourceMap, Span};

pub mod code {
    pub const UNEXPECTED_CHAR: &str = "E0001";
    pub const UNTERMINATED_STRING: &str = "E0002";
    pub const BAD_ESCAPE: &str = "E0003";
    pub const NUMBER_OUT_OF_RANGE: &str = "E0004";
    pub const UNEXPECTED_TOKEN: &str = "E0005";
    pub const UNEXPECTED_EOF: &str = "E0006";
    pub const UNSUPPORTED_IN_BUILD: &str = "E0007";
    pub const EXPECTED_SEMICOLON: &str = "E0008";
    pub const UNTERMINATED_COMMENT: &str = "E0009";
    /// A program nested so deeply that reading it would run the parser out of
    /// stack. Reported once, where the nesting passes its limit.
    pub const NESTED_TOO_DEEPLY: &str = "E0010";
    pub const NO_MAIN: &str = "E0100";
    pub const BAD_MAIN_SIGNATURE: &str = "E0101";
    pub const UNDECLARED: &str = "E0110";
    pub const PRIVATE: &str = "E0113";
    /// An argument written with a name that no parameter of the callee answers to.
    pub const ARGUMENT_NAME: &str = "E0114";
    /// A default argument written where it cannot stand, or a call that leaves
    /// out an argument with nothing to stand in for it.
    pub const DEFAULT_ARGUMENT: &str = "E0115";
    /// A closure reads a name of the function that writes it, and a bare
    /// function address carries nothing with it.
    pub const CLOSURE_CAPTURE: &str = "E0116";
    pub const DUPLICATE_DEFINITION: &str = "E0111";
    pub const WRONG_ARITY: &str = "E0112";
    pub const NON_EXHAUSTIVE: &str = "E0133";
    pub const LOSSY_CONVERSION: &str = "E0200";
    pub const TYPE_MISMATCH: &str = "E0201";
    pub const NOT_BOOLEAN: &str = "E0202";
    pub const ASSIGN_TO_CONST: &str = "E0203";
    pub const LITERAL_OUT_OF_RANGE: &str = "E0204";
    pub const LAYOUT: &str = "E0205";
    pub const MISSING_FIELD: &str = "E0207";
    /// A parameter written where a value goes, with no type written and no
    /// slot to answer one.
    pub const MISSING_TYPE: &str = "E0208";
    /// A bound asks a type for a trait it does not stand behind.
    pub const NO_TRAIT_IMPL: &str = "E0300";
    /// An `impl` does not answer what its trait asks for.
    pub const MISSING_TRAIT_METHOD: &str = "E0301";
    /// The same `impl` of a trait for a type, written twice.
    pub const DUPLICATE_TRAIT_IMPL: &str = "E0302";
    /// A method name two traits in scope both answer.
    pub const AMBIGUOUS_TRAIT_METHOD: &str = "E0303";
    /// A call cannot say what its bound asks of the type it passed.
    pub const BOUND_NOT_SATISFIED: &str = "E0304";
    /// A method an `impl` writes that its trait does not name.
    pub const NOT_A_TRAIT_METHOD: &str = "E0305";
    /// An `impl` written where it owns neither the trait nor the type.
    pub const ORPHAN_IMPL: &str = "E0306";
    /// An `impl` says the wrong number of arguments to its trait.
    pub const TRAIT_ARGUMENTS: &str = "E0307";
    /// An operator on a type that no `impl` of its trait answers.
    pub const NO_OPERATOR_IMPL: &str = "E0401";
    /// An untyped literal on the right of an overloaded operator fits more
    /// than one `impl`, and nothing says which one the call means.
    pub const AMBIGUOUS_OPERATOR: &str = "E0403";
    pub const LINK_FAILED: &str = "E0900";
    pub const SOURCE_IO: &str = "E0901";
    pub const CODEGEN_FAILED: &str = "E0902";
    /// Two `c_import`s that read the same headers, which spell
    /// two distinct types for one C vocabulary.
    pub const DUPLICATE_C_IMPORT: &str = "W0002";
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub span: Option<Span>,
    /// What sits after the carets, saying what the span was found to be.
    pub label: Option<String>,
    pub note: Option<String>,
    /// What the programmer should do next.
    pub help: Option<String>,
    /// Another place the message points at: where a name was first declared,
    /// where a bound was written, what a call reached.
    pub related: Vec<(Span, String)>,
}

impl Diagnostic {
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code,
            message: message.into(),
            span: None,
            label: None,
            note: None,
            help: None,
            related: Vec::new(),
        }
    }

    pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            code,
            message: message.into(),
            span: None,
            label: None,
            note: None,
            help: None,
            related: Vec::new(),
        }
    }

    pub fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn with_related(mut self, span: Span, message: impl Into<String>) -> Self {
        self.related.push((span, message.into()));
        self
    }

    /// Every word a diagnostic shows a person: the message, what sits under the
    /// carets, the note, the help, and what each related place says.
    pub fn words(&self) -> Vec<&str> {
        let mut words = vec![self.message.as_str()];
        words.extend(self.label.as_deref());
        words.extend(self.note.as_deref());
        words.extend(self.help.as_deref());
        words.extend(self.related.iter().map(|(_, m)| m.as_str()));
        words
    }
}

/// One line of source, with carets under the span and what the span was found
/// to be written beside them. Every snippet of one diagnostic shares a gutter
/// width, so the bars line up down the page.
fn snippet(sources: &SourceMap, span: Span, label: &str, gutter: usize) -> String {
    let text = sources.drawn_line(span.file, span.start);
    let (line, _) = sources.line_col(span.file, span.start);
    let blank = " ".repeat(gutter);
    let room = text.chars().count();
    let start = sources
        .drawn_column(span.file, span.start)
        .saturating_sub(1);
    let end = span.start + span.len.max(1);
    // A span that runs past the line is drawn to the end of the line and says
    // so, rather than raining carets over the next one.
    let past = sources.line_col(span.file, end).0 > line;
    let full = room.saturating_sub(start).max(1);
    let caret_len = if past {
        full
    } else {
        sources
            .drawn_column(span.file, end)
            .saturating_sub(start + 1)
            .max(1)
    }
    .min(full);
    let mut out = format!("\n{blank} |\n{line:>gutter$} | {text}\n{blank} | ");
    for _ in 0..start {
        out.push(' ');
    }
    for _ in 0..caret_len {
        out.push('^');
    }
    if !label.is_empty() {
        out.push(' ');
        out.push_str(label);
    }
    // The mark saying the span goes on comes last: the label is the part worth
    // reading first.
    if past {
        out.push_str(" ...");
    }
    out
}

pub fn render(sources: &SourceMap, diagnostic: &Diagnostic) -> String {
    let mut out = match diagnostic.span {
        Some(span) => {
            let (line, _) = sources.line_col(span.file, span.start);
            let col = sources.drawn_column(span.file, span.start);
            format!(
                "{}:{}:{}: {}[{}]: {}",
                sources.name_of(span.file),
                line,
                col,
                diagnostic.severity.as_str(),
                diagnostic.code,
                diagnostic.message
            )
        }
        None => format!(
            "{}[{}]: {}",
            diagnostic.severity.as_str(),
            diagnostic.code,
            diagnostic.message
        ),
    };

    let gutter = std::iter::once(diagnostic.span)
        .flatten()
        .chain(diagnostic.related.iter().map(|(span, _)| *span))
        .map(|span| sources.line_col(span.file, span.start).0)
        .fold(1usize, |wide, line| wide.max(line.to_string().len()));

    if let Some(span) = diagnostic.span {
        out.push_str(&snippet(
            sources,
            span,
            diagnostic.label.as_deref().unwrap_or(""),
            gutter,
        ));
    }

    for (span, message) in &diagnostic.related {
        let (line, _) = sources.line_col(span.file, span.start);
        let col = sources.drawn_column(span.file, span.start);
        out.push_str(&format!(
            "\n{}--> {}:{line}:{col}",
            " ".repeat(gutter),
            sources.name_of(span.file)
        ));
        out.push_str(&snippet(sources, *span, message, gutter));
    }

    let blank = " ".repeat(gutter + 1);
    if let Some(note) = &diagnostic.note {
        out.push_str(&format!("\n{blank}= note: {note}"));
    }
    if let Some(help) = &diagnostic.help {
        out.push_str(&format!("\n{blank}= help: {help}"));
    }

    out
}

/// The candidate that a misspelling of `written` most likely meant, the way a
/// compiler names the one it thinks the programmer reached for.
/// Drop a diagnostic that says over again what one already says. The phases
/// each have their own look at the program, and the same name defined twice
/// is one story, not two.
pub fn dedup(diagnostics: &mut Vec<Diagnostic>) {
    let mut told: Vec<(Severity, String, Option<Span>, String)> = Vec::new();
    diagnostics.retain(|diagnostic| {
        let key = (
            diagnostic.severity,
            diagnostic.code.to_string(),
            diagnostic.span,
            diagnostic.message.clone(),
        );
        if told.contains(&key) {
            return false;
        }
        told.push(key);
        true
    });
}

/// Everything a diagnostic has to say, in the order a person reads it, for a
/// place that shows one block of text rather than the source under it: an
/// editor's hover, a problem panel, a test failure.
pub fn describe(sources: &SourceMap, diagnostic: &Diagnostic) -> String {
    let mut text = diagnostic.message.clone();
    if let Some(label) = &diagnostic.label {
        text.push('\n');
        text.push_str(label);
    }
    for (span, label) in &diagnostic.related {
        let (line, column) = sources.line_col(span.file, span.start);
        text.push_str(&format!(
            "\n  --> {}:{}:{}: {label}",
            sources.name_of(span.file),
            line,
            column
        ));
    }
    if let Some(note) = &diagnostic.note {
        text.push_str(&format!("\n  = note: {note}"));
    }
    if let Some(help) = &diagnostic.help {
        text.push_str(&format!("\n  = help: {help}"));
    }
    text
}

/// Put the complaints in the order a person reads the program: first the file
/// that was named on the command line, then the ones it read, and in each the
/// earlier line first. A complaint that names no place goes last.
pub fn order(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by_key(|diagnostic| {
        (
            diagnostic.span.is_none(),
            diagnostic.span.map_or((usize::MAX, usize::MAX), |span| {
                (span.file.0 as usize, span.start as usize)
            }),
        )
    });
}

/// A count and the noun that agrees with it: `1 argument`, `2 arguments`.
pub fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// The shorthand a compiler's own notes fall into and a programmer has no way
/// to look up: milestone numbers (`M3`), design-decision numbers (`D25`), the
/// design document, and the word `milestone` itself. An error code is exempt,
/// because the message prints it beside the words, and so is an optimisation
/// level, because `-O0` and `default<O2>` are what a linker command reads.
pub fn internal_shorthand(text: &str) -> Option<String> {
    let lowered = text.to_lowercase();
    for word in ["milestone", "design"] {
        if lowered.contains(word) {
            return Some(word.to_string());
        }
    }
    if text.contains('§') {
        return Some("§".to_string());
    }
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        let mut letters = word.chars();
        let Some(first) = letters.next() else {
            continue;
        };
        if !first.is_ascii_uppercase() || first == 'E' || first == 'O' {
            continue;
        }
        let digits: Vec<char> = letters.collect();
        if !digits.is_empty()
            && digits.len() <= 2
            && digits.iter().all(|digit| digit.is_ascii_digit())
        {
            return Some(word.to_string());
        }
    }
    None
}

pub fn similar_name<'a>(
    written: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let budget = written.chars().count().max(3) / 3;
    let mut best: Option<(usize, &'a str)> = None;
    for candidate in candidates {
        let distance = distance(written, candidate);
        let spelled_alike = is_abbreviation(written, candidate);
        if distance > budget && !spelled_alike {
            continue;
        }
        let rank = if spelled_alike {
            distance
        } else {
            distance + 100
        };
        if best.is_none_or(|(known, _)| rank < known) {
            best = Some((rank, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

/// The candidates nearest to what was written, nearest first, no more than
/// `limit` of them. A list of what exists is worth showing even when nothing
/// is close enough to be *the* thing meant.
pub fn closest_names<'a>(
    written: &str,
    candidates: impl IntoIterator<Item = &'a str>,
    limit: usize,
) -> Vec<&'a str> {
    let mut ranked: Vec<(usize, &'a str)> = candidates
        .into_iter()
        .map(|candidate| (distance(written, candidate), candidate))
        .collect();
    ranked.sort_by_key(|(distance, candidate)| (*distance, *candidate));
    ranked.truncate(limit);
    ranked.into_iter().map(|(_, candidate)| candidate).collect()
}

/// Names one edit of each other, or one a prefix of the other: `len` is what
/// someone writing `length` meant, and `x` is what someone writing `z` reached for.
fn is_abbreviation(a: &str, b: &str) -> bool {
    let (short, long) = if a.chars().count() <= b.chars().count() {
        (a, b)
    } else {
        (b, a)
    };
    short.chars().count() >= 2 && long.starts_with(short)
}

/// How far one spelling is from another: inserts, deletes, changes, and the
/// two letters a fast hand swaps.
fn distance(a: &str, b: &str) -> usize {
    let left: Vec<char> = a.chars().collect();
    let right: Vec<char> = b.chars().collect();
    let mut steps = vec![vec![0usize; right.len() + 1]; left.len() + 1];
    for (i, row) in steps.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=right.len() {
        steps[0][j] = j;
    }
    for i in 1..=left.len() {
        for j in 1..=right.len() {
            let same = usize::from(left[i - 1] != right[j - 1]);
            let mut best = (steps[i - 1][j] + 1)
                .min(steps[i][j - 1] + 1)
                .min(steps[i - 1][j - 1] + same);
            // Two letters written in the wrong order are one mistake, not two.
            if i > 1 && j > 1 && left[i - 1] == right[j - 2] && left[i - 2] == right[j - 1] {
                best = best.min(steps[i - 2][j - 2] + 1);
            }
            steps[i][j] = best;
        }
    }
    steps[left.len()][right.len()]
}

pub fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(|d| d.severity == Severity::Error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dux_source::FileId;

    #[test]
    fn shorthand_names_the_milestone_and_decision_numbers_it_finds() {
        assert_eq!(
            internal_shorthand("a range (lands at M3)"),
            Some("M3".to_string())
        );
        assert_eq!(
            internal_shorthand("D25: implicit conversion is rarely free"),
            Some("D25".to_string())
        );
        assert_eq!(
            internal_shorthand("this is a milestone limitation"),
            Some("milestone".to_string())
        );
        assert_eq!(
            internal_shorthand("the promise §15 will one day hold"),
            Some("§".to_string())
        );
        assert_eq!(
            internal_shorthand("see DESIGN.md 6.3 for the layout"),
            Some("design".to_string())
        );
    }

    #[test]
    fn the_words_a_programmer_reads_every_day_are_not_shorthand() {
        for words in [
            "an `i32` does not fit a `u64` for free; write `as u64`",
            "optimise with default<O2> instead of -O0",
            "error[E0007]: printing an array is not supported yet",
            "the language allows this; this version of the compiler does not compile it yet",
            "serve an editor over stdin and stdout (LSP, stdio)",
        ] {
            assert_eq!(internal_shorthand(words), None, "{words}");
        }
    }

    #[test]
    fn renders_location_snippet_and_caret() {
        let mut sources = SourceMap::new();
        let file = sources.add("app.dux", "fn main() { nope }");
        let diagnostic =
            Diagnostic::error("E0001", "unexpected token").with_span(Span::new(file, 12, 4));
        let rendered = render(&sources, &diagnostic);
        assert!(
            rendered.starts_with("app.dux:1:13: error[E0001]: unexpected token"),
            "{rendered}"
        );
        assert!(rendered.contains("fn main() { nope }"), "{rendered}");
        assert!(rendered.contains("^^^^"), "{rendered}");
    }

    #[test]
    fn every_bar_stands_in_the_same_column() {
        let mut sources = SourceMap::new();
        let file = sources.add("app.dux", "fn main() {\n    nope = 1\n}\n");
        let diagnostic = Diagnostic::error("E0001", "unreadable")
            .with_span(Span::new(file, 17, 4))
            .with_related(Span::new(file, 12, 4), "the name is written here");
        let drawn = render(&sources, &diagnostic);
        let bars: Vec<usize> = drawn
            .lines()
            .filter_map(|line| {
                let at = line.find('|')?;
                line[..at]
                    .chars()
                    .all(|letter| letter.is_ascii_digit() || letter == ' ')
                    .then_some(at)
            })
            .collect();
        assert!(bars.len() >= 4, "{drawn}");
        assert!(
            bars.windows(2).all(|pair| pair[0] == pair[1]),
            "the bars stand at {bars:?}:\n{drawn}"
        );
    }

    #[test]
    fn a_caret_lands_under_the_letter_it_names_even_behind_a_tab() {
        let drawn = drawn_under("fn main() {\n\tnope = 1\n}\n", 13, 4);
        let source = drawn
            .lines()
            .find(|line| line.contains("nope"))
            .expect("line");
        let carets = drawn
            .lines()
            .find(|line| line.contains('^'))
            .expect("carets");
        let named = source.find("nope").expect("the name is drawn");
        assert_eq!(carets.find('^'), Some(named), "\n{drawn}");
    }

    #[test]
    fn a_caret_lands_under_the_letter_it_names_behind_a_letter_wider_than_one() {
        let drawn = drawn_under("fn main() {\n    \u{00e9} = 1\n}\n", 16, 2);
        let letter = "\u{00e9}";
        let source = drawn
            .lines()
            .find(|line| line.contains(letter))
            .expect("line");
        let carets = drawn
            .lines()
            .find(|line| line.contains('^'))
            .expect("carets");
        let named = source.find(letter).expect("the letter is drawn");
        assert_eq!(carets.find('^'), Some(named), "\n{drawn}");
    }

    /// One line of source, complained about at one span, as the terminal sees
    /// it.
    fn drawn_under(written: &str, at: u32, len: u32) -> String {
        let mut sources = SourceMap::new();
        let file = sources.add("app.dux", written);
        render(
            &sources,
            &Diagnostic::error("E0001", "unreadable")
                .with_span(Span::new(file, at, len))
                .with_label("not found"),
        )
    }

    #[test]
    fn renders_a_label_beside_the_carets() {
        let mut sources = SourceMap::new();
        let file = sources.add("app.dux", "fn main() { nope }");
        let diagnostic = Diagnostic::error("E0110", "cannot find value `nope` in this scope")
            .with_span(Span::new(file, 12, 4))
            .with_label("not found in this scope");
        let rendered = render(&sources, &diagnostic);
        assert!(
            rendered.contains("^^^^ not found in this scope"),
            "{rendered}"
        );
    }

    #[test]
    fn a_span_past_the_line_end_is_clipped() {
        let mut sources = SourceMap::new();
        let file = sources.add("app.dux", "match o {\n    Some(x) => x,\n}");
        let diagnostic = Diagnostic::error("E0133", "non-exhaustive")
            .with_span(Span::new(file, 0, 24))
            .with_label("pattern `None` not covered");
        let rendered = render(&sources, &diagnostic);
        assert!(
            rendered.contains("^^^^^^^^^ pattern `None` not covered ..."),
            "{rendered}"
        );
        assert!(!rendered.contains("^^^^^^^^^^^^^^^^^^^^^^^^"), "{rendered}");
    }

    #[test]
    fn renders_note_and_help_in_their_own_words() {
        let sources = SourceMap::new();
        let diagnostic = Diagnostic::error("E0100", "no main function")
            .with_note("expected `fn main()`")
            .with_help("write `fn main() {}` in the package `main`");
        let rendered = render(&sources, &diagnostic);
        assert_eq!(
            rendered,
            "error[E0100]: no main function\n  = note: expected `fn main()`\n  = help: write `fn main() {}` in the package `main`"
        );
    }

    #[test]
    fn a_second_span_is_shown_where_it_lives() {
        let mut sources = SourceMap::new();
        let file = sources.add("app.dux", "fn f() {}\n\nfn f() {}");
        let diagnostic = Diagnostic::error("E0111", "the name `f` is defined more than once")
            .with_span(Span::new(file, 10, 7))
            .with_label("`f` defined again here")
            .with_related(Span::new(file, 0, 7), "previous definition of `f` here");
        let rendered = render(&sources, &diagnostic);
        assert!(rendered.contains("--> app.dux:1:1"), "{rendered}");
        assert!(
            rendered.contains("previous definition of `f` here"),
            "{rendered}"
        );
    }

    #[test]
    fn a_misspelling_is_answered_with_the_name_it_reached_for() {
        assert_eq!(similar_name("x", ["y", "width"]), Some("y"));
        assert_eq!(similar_name("lenght", ["len", "width"]), Some("len"));
        assert_eq!(similar_name("length", ["len", "width"]), Some("len"));
        assert_eq!(similar_name("show", ["sow", "draw"]), Some("sow"));
        assert_eq!(similar_name("opne", ["open", "close"]), Some("open"));
        assert_eq!(similar_name("colour", ["color", "counter"]), Some("color"));
        assert_eq!(similar_name("totally_different", ["x", "y"]), None);
        assert_eq!(similar_name("name", std::iter::empty::<&str>()), None);
    }

    #[test]
    fn warnings_are_not_errors() {
        assert!(!has_errors(&[Diagnostic::warning("W0001", "unused")]));
        assert!(has_errors(&[Diagnostic::error("E0001", "bad")]));
        let _ = FileId(0);
    }
}
