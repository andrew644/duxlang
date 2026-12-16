//! What the checker says about calls that reach a method through a trait: a
//! bounded parameter's methods are the ones its bounds name, an `impl` says
//! what a concrete type can do, and what a call puts in a parameter's place
//! answers for the parameter.

use dux_diag::Diagnostic;
use dux_hir::{check, resolve};
use dux_source::SourceMap;

fn diagnose(source: &str) -> Vec<Diagnostic> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source.to_string());
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed.diagnostics.is_empty(),
        "fixture must parse: {:?}",
        parsed.diagnostics
    );
    // The compiler proper spreads a parameter written `impl Trait` into a
    // bounded parameter before it reads a single name; a check that is to see
    // what the program sees has to do the same.
    let mut program = parsed.program;
    program.name_the_anonymous();
    let mut diagnostics = resolve(&program).diagnostics;
    diagnostics.extend(check(&mut program));
    diagnostics
}

fn codes(source: &str) -> Vec<&'static str> {
    diagnose(source)
        .iter()
        .filter(|d| matches!(d.severity, dux_diag::Severity::Error))
        .map(|d| d.code)
        .collect()
}

const ORD: &str = "trait Ord {
    fn less(self, other: Self) -> bool
    fn same(self, other: Self) -> bool
}

impl Ord for i32 {
    fn less(self, other: i32) -> bool {
        return self < other
    }

    fn same(self, other: i32) -> bool {
        return self == other
    }
}
";

#[test]
fn a_number_carries_the_methods_of_the_traits_implemented_for_it() {
    let source = format!(
        "{ORD}
fn main() {{
    a := 3
    b := 5
    if a.less(b) {{
        c := a.same(b)
    }}
}}
"
    );
    assert_eq!(codes(&source), Vec::<&str>::new());
}

#[test]
fn a_bounded_parameter_has_the_methods_its_bounds_name() {
    let source = format!(
        "{ORD}
fn pick<T: Ord>(a: T, b: T) -> T {{
    if a.less(b) {{
        return a
    }}
    return b
}}

fn main() {{
    a := pick(3, 5)
}}
"
    );
    assert_eq!(codes(&source), Vec::<&str>::new());
}

#[test]
fn a_method_no_bound_names_is_refused_where_the_body_is_written() {
    let source = format!(
        "{ORD}
fn pick<T: Ord>(a: T, b: T) -> T {{
    return a.greater(b)
}}

fn main() {{
    a := pick(3, 5)
}}
"
    );
    let found = codes(&source);
    assert_eq!(found, ["E0305"], "{found:?}");
    let report = diagnose(&source).remove(0);
    assert!(
        report.message.contains("no method `greater` found for `T`"),
        "{}",
        report.message
    );
    assert!(
        report.help.unwrap().contains("put that trait on `T`"),
        "the help says how to fix it"
    );
}

#[test]
fn the_operators_are_not_part_of_a_bound() {
    let source = format!(
        "{ORD}
fn pick<T: Ord>(a: T, b: T) -> bool {{
    return a < b
}}

fn main() {{
    a := pick(3, 5)
}}
"
    );
    let found = codes(&source);
    assert!(found.contains(&"E0201"), "{found:?}");
    let reports = diagnose(&source);
    assert!(
        reports
            .iter()
            .any(|d| d.message == "there is no `<` between `T` values"),
        "{:?}",
        reports.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn a_call_answers_for_the_parameter_it_fills_in() {
    let source = format!(
        "{ORD}
struct Pair {{
    a: i32,
}}

fn pick<T: Ord>(a: T, b: T) -> T {{
    if a.less(b) {{
        return a
    }}
    return b
}}

fn main() {{
    a := pick(Pair {{ a: 1 }}, Pair {{ a: 2 }})
}}
"
    );
    let reports = diagnose(&source);
    let found = codes(&source);
    assert_eq!(found, ["E0300"], "{found:?}");
    assert!(
        reports[0]
            .message
            .contains("the trait bound `Pair: Ord` is not satisfied"),
        "{}",
        reports[0].message
    );
}

#[test]
fn a_number_answers_the_bound_a_call_puts_in_its_place() {
    let source = format!(
        "{ORD}
fn pick<T: Ord>(a: T, b: T) -> T {{
    if a.less(b) {{
        return a
    }}
    return b
}}

fn main() {{
    a := pick(3, 5)
    b := pick(1, 9)
}}
"
    );
    assert_eq!(codes(&source), Vec::<&str>::new());
}

#[test]
fn a_default_is_read_once_and_reaches_the_method_the_impl_wrote() {
    let source = "trait Ord {
    fn less(self, other: Self) -> bool

    fn not_less(self, other: Self) -> bool {
        if other.less(self) {
            return false
        }
        return true
    }
}

impl Ord for i32 {
    fn less(self, other: i32) -> bool {
        return self < other
    }
}

fn main() {
    a := 3
    if a.not_less(2) {
        b := 1
    }
}
";
    assert_eq!(codes(source), Vec::<&str>::new());
}

#[test]
fn two_traits_bringing_one_name_to_one_type_are_said_apart() {
    let source = "trait Show {
    fn tell(self) -> i32
}

trait Record {
    fn tell(self) -> i32
}

struct Point {
    x: i32,
}

impl Show for Point {
    fn tell(self) -> i32 {
        return self.x
    }
}

impl Record for Point {
    fn tell(self) -> i32 {
        return self.x
    }
}

fn main() {
    p := Point { x: 1 }
    n := p.tell()
}
";
    let reports = diagnose(source);
    assert_eq!(codes(source), ["E0303"], "{reports:?}");
    assert!(
        reports[0].message.contains("`Show`") && reports[0].message.contains("`Record`"),
        "{} names both traits",
        reports[0].message
    );
}

#[test]
fn spelling_the_trait_out_chooses_between_them() {
    let source = "trait Show {
    fn tell(self) -> i32
}

trait Record {
    fn tell(self) -> i32
}

struct Point {
    x: i32,
}

impl Show for Point {
    fn tell(self) -> i32 {
        return self.x
    }
}

impl Record for Point {
    fn tell(self) -> i32 {
        return self.x
    }
}

fn main() {
    p := Point { x: 1 }
    n := Show.tell(p)
    m := Record.tell(p)
}
";
    assert_eq!(codes(source), Vec::<&str>::new());
}

#[test]
fn a_trait_named_where_no_impl_reaches_it_is_said() {
    let source = "trait Show {
    fn tell(self) -> i32
}

struct Point {
    x: i32,
}

fn main() {
    p := Point { x: 1 }
    n := Show.tell(p)
}
";
    let reports = diagnose(source);
    assert_eq!(codes(source), ["E0300"], "{reports:?}");
    assert!(
        reports[0]
            .message
            .contains("the trait bound `Point: Show` is not satisfied"),
        "{}",
        reports[0].message
    );
}

#[test]
fn a_method_that_does_not_answer_what_the_trait_asked_is_refused() {
    let source = "trait Show {
    fn tell(self) -> i32
}

struct Point {
    x: i32,
}

impl Show for Point {
    fn tell(self) -> string {
        return \"x\"
    }
}

fn main() {
    p := Point { x: 1 }
}
";
    let reports = diagnose(source);
    let found = codes(source);
    assert!(found.contains(&"E0301"), "{found:?}");
    assert!(
        reports.iter().any(|d| d
            .message
            .contains("`tell` does not answer what `Show.tell` asks")),
        "{:?}",
        reports.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn a_parameter_with_no_bound_is_as_silent_as_it_has_always_been() {
    let source = "struct Point {
    x: i32,
}

fn hold<T>(a: T) -> T {
    return a
}

fn main() {
    p := hold(Point { x: 1 })
    n := hold(3)
}
";
    assert_eq!(codes(source), Vec::<&str>::new());
}

#[test]
fn a_struct_that_stands_behind_a_trait_answers_the_call() {
    let source = "trait Show {
    fn tell(self) -> i32
}

struct Point {
    x: i32,
}

impl Show for Point {
    fn tell(self) -> i32 {
        return self.x
    }
}

fn main() {
    p := Point { x: 7 }
    n := p.tell()
}
";
    assert_eq!(codes(source), Vec::<&str>::new());
}

#[test]
fn a_generic_impl_answers_for_every_instantiation_of_its_type() {
    let source = "trait Show {
    fn tell(self) -> i32
}

struct Pair<T> {
    value: T,
}

impl<T> Show for Pair<T> {
    fn tell(self) -> i32 {
        return 1
    }
}

fn main() {
    a := Pair<i32> { value: 3 }
    n := a.tell()
}
";
    assert_eq!(codes(source), Vec::<&str>::new());
}

#[test]
fn a_self_value_returned_from_a_trait_method_is_the_type_that_implements_it() {
    let source = "trait Pick {
    fn other(self, next: Self) -> Self
}

struct Point {
    x: i32,
}

impl Pick for Point {
    fn other(self, next: Point) -> Point {
        return next
    }
}

fn main() {
    p := Point { x: 1 }
    q := Point { x: 2 }
    r := p.other(q)
    n := r.x
}
";
    assert_eq!(codes(source), Vec::<&str>::new());
}

#[test]
fn the_arguments_of_an_impl_answer_for_its_own_parameters() {
    let source = "trait Ord {
    fn less(self, other: Self) -> bool
}

impl Ord for i32 {
    fn less(self, other: i32) -> bool {
        return self < other
    }
}

trait Show {
    fn tell(self) -> i32
}

struct Box<T> {
    value: T,
}

impl<T: Ord> Show for Box<T> {
    fn tell(self) -> i32 {
        return 1
    }
}

fn main() {
    a := Box<i32> { value: 3 }
    n := a.tell()
}
";
    assert_eq!(codes(source), Vec::<&str>::new());

    let source = "trait Ord {
    fn less(self, other: Self) -> bool
}

trait Show {
    fn tell(self) -> i32
}

struct Box<T> {
    value: T,
}

struct Loose {
    x: i32,
}

impl<T: Ord> Show for Box<T> {
    fn tell(self) -> i32 {
        return 1
    }
}

fn main() {
    a := Box<Loose> { value: Loose { x: 1 } }
    n := a.tell()
}
";
    let reports = diagnose(source);
    assert_eq!(codes(source), ["E0300"], "{reports:?}");
    assert!(
        reports[0]
            .message
            .contains("the trait bound `Loose: Ord` is not satisfied"),
        "{}",
        reports[0].message
    );
}

const MARK: &str = "trait Mark {
    fn mark(self) -> i32
}

impl Mark for i32 {
    fn mark(self) -> i32 {
        return self
    }
}

struct Tag {
    id: i32,
}

impl Mark for Tag {
    fn mark(self) -> i32 {
        return self.id
    }
}

struct Silent {
    id: i32,
}
";

#[test]
fn a_parameter_written_impl_trait_holds_anything_that_answers_the_bound() {
    let source = format!(
        "{MARK}
fn stamp(one: impl Mark) -> i32 {{
    return one.mark()
}}

fn main() {{
    println(stamp(3))
    println(stamp(Tag {{ id: 4 }}))
}}
"
    );
    assert_eq!(codes(&source), Vec::<&str>::new());
}

#[test]
fn a_parameter_written_impl_trait_refuses_what_does_not_answer_the_bound() {
    let source = format!(
        "{MARK}
fn stamp(one: impl Mark) -> i32 {{
    return one.mark()
}}

fn main() {{
    println(stamp(Silent {{ id: 4 }}))
}}
"
    );
    assert_eq!(codes(&source), vec!["E0300"]);
}

#[test]
fn two_parameters_written_impl_trait_need_not_hold_the_same_type() {
    let source = format!(
        "{MARK}
fn pair(one: impl Mark, other: impl Mark) -> i32 {{
    return one.mark() + other.mark()
}}

fn main() {{
    println(pair(3, Tag {{ id: 4 }}))
}}
"
    );
    assert_eq!(codes(&source), Vec::<&str>::new());
}

#[test]
fn a_parameter_written_impl_trait_answers_to_its_own_name() {
    let source = format!(
        "{MARK}
fn pair(one: impl Mark, other: impl Mark) -> i32 {{
    return one.mark() + other.mark()
}}

fn main() {{
    println(pair(3, Silent {{ id: 4 }}))
}}
"
    );
    let reports = diagnose(&source);
    let note = reports
        .iter()
        .find(|report| report.code == "E0300")
        .expect("the second argument is the one that fails")
        .note
        .clone()
        .expect("the report says which parameter the type fell short of");
    assert!(
        note.contains("`other`"),
        "the message names the parameter the program wrote: {note}"
    );
}
