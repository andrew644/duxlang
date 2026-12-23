//! What a `for .. in` may walk. Ranges, arrays, slices and strings are made
//! of places; anything else walks by handing out one item at a time.

use dux_diag::Diagnostic;
use dux_hir::{check, resolve};
use dux_source::SourceMap;

fn diagnose(source: &str) -> Vec<Diagnostic> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source.to_string());
    let lexed = dux_lexer::lex(&sources, file);
    let mut parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed
            .diagnostics
            .iter()
            .all(|d| d.code == dux_diag::code::UNSUPPORTED_IN_BUILD),
        "fixture must parse: {:?}",
        parsed.diagnostics
    );
    let resolved = resolve(&parsed.program);
    assert!(
        resolved.diagnostics.is_empty(),
        "fixture must resolve cleanly first: {:?}",
        resolved.diagnostics
    );
    check(&mut parsed.program)
}

#[track_caller]
fn refused(source: &str, wanted: &str) {
    let found: Vec<String> = diagnose(source)
        .iter()
        .filter(|diagnostic| diagnostic.severity == dux_diag::Severity::Error)
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    assert!(
        found.iter().any(|message| message.contains(wanted)),
        "expected a complaint containing {wanted:?}, found {found:?}"
    );
}

#[track_caller]
fn accepted(source: &str) {
    let errors: Vec<String> = diagnose(source)
        .iter()
        .filter(|diagnostic| diagnostic.severity == dux_diag::Severity::Error)
        .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
        .collect();
    assert!(
        errors.is_empty(),
        "expected the walk to be accepted: {errors:?}"
    );
}

/// A walk that counts down, and a loop that walks it. The bodies are blank on
/// purpose: what a body does is nobody's business here, and a blank one is a
/// nop.
const WALKS: &str = r#"
package main

struct Steps {
    from: i32,
}

impl Steps {
    fn next(self: *Steps) -> Option<i32> {
        if self.from == 0 {
            return None
        }
        self.from -= 1
        return Some(self.from + 1)
    }
}

fn main() {
    steps := Steps { from: 3 }
    for n in steps { }
}
"#;

#[test]
fn a_value_with_a_next_walks() {
    accepted(WALKS);
}

#[test]
fn the_item_is_what_the_some_carries() {
    accepted(&WALKS.replace(
        "for n in steps { }",
        "for n in steps {
        wider := n * 2
        narrower := n + 1
    }",
    ));
    refused(
        &WALKS.replace("for n in steps { }", "for n in steps { wholed: bool = n }"),
        "expected `bool`, found `i32`",
    );
}

#[test]
fn a_value_that_hands_out_nothing_does_not_walk() {
    refused(
        r#"
package main

struct Point {
    x: i32,
}

fn main() {
    here := Point { x: 1 }
    for p in here { }
}
"#,
        "`for .. in` cannot walk a `Point`",
    );
}

#[test]
fn a_next_that_answers_with_no_option_is_no_walk() {
    refused(
        r#"
package main

struct Ticker {
    from: i32,
}

impl Ticker {
    fn next(self: *Ticker) -> i32 {
        return self.from
    }
}

fn main() {
    tick := Ticker { from: 1 }
    for n in tick { }
}
"#,
        "whose `next()` answers `Option<T>`, but this one answers `i32`",
    );
}

#[test]
fn a_next_that_walks_a_copy_never_gets_anywhere() {
    refused(
        r#"
package main

struct Copying {
    from: i32,
}

impl Copying {
    fn next(self) -> Option<i32> {
        return Some(self.from)
    }
}

fn main() {
    copies := Copying { from: 3 }
    for n in copies { }
}
"#,
        "walks with a `next` that takes `self` by value",
    );
}

#[test]
fn a_walk_counts_no_places() {
    refused(
        &WALKS.replace("for n in steps { }", "for i, n in steps { }"),
        "counts places, and a `Steps` walks no places",
    );
}

#[test]
fn a_walk_written_once_walks_every_filling_of_it() {
    accepted(
        r#"
package main

struct Bag<T> {
    items: []T,
    at: usize,
}

impl Bag<T> {
    fn next(self: *Bag<T>) -> Option<T> {
        if self.at >= self.items.len() {
            return None
        }
        got := self.items[self.at]
        self.at += 1
        return Some(got)
    }
}

fn main() {
    words: []string = ["one", "two"]
    bag := Bag<string> { items: words, at: 0 }
    for word in bag { }
    numbers: []i32 = [1, 2]
    holes := Bag<i32> { items: numbers, at: 0 }
    for hole in holes { }
}
"#,
    );
}

#[test]
fn a_walk_brought_by_a_trait_walks_too() {
    accepted(
        r#"
package main

trait Steps {
    fn next(self: *Self) -> Option<i32>;
}

struct Ticker {
    from: i32,
}

impl Steps for Ticker {
    fn next(self: *Ticker) -> Option<i32> {
        return None
    }
}

fn main() {
    tick := Ticker { from: 1 }
    for n in tick { }
}
"#,
    );
}

#[test]
fn ranges_arrays_slices_and_strings_still_walk() {
    accepted(
        r#"
package main

fn main() {
    for n in 0..3 { }
    for m in 1..=3 { }
    for v in [1, 2, 3] { }
    for i, v in [1, 2, 3] { }
    letters: []u8 = [1, 2]
    for letter in letters { }
    words: []string = ["one", "two"]
    for word in words { }
}
"#,
    );
}
