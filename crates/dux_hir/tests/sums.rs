use dux_diag::Diagnostic;
use dux_hir::{check, resolve};
use dux_source::SourceMap;

const SUMS: &str = "enum Shape {
    Circle(f32),
    Rect { w: f32, h: f32 },
    Empty,
}

enum Code {
    One,
    Two,
}
";

/// A fixture is a fragment of a program; the resolver wants a whole one.
fn completed(source: &str) -> String {
    match source.contains("fn main") {
        true => source.to_string(),
        false => format!("{source}\nfn main() {{ return }}\n"),
    }
}

fn diagnose(source: &str) -> Vec<Diagnostic> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", completed(source));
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
        "checker fixtures must resolve cleanly first: {:?}",
        resolved.diagnostics
    );
    check(&mut parsed.program)
}

fn codes_of(diagnostics: &[Diagnostic]) -> Vec<&'static str> {
    diagnostics.iter().map(|d| d.code).collect()
}

fn codes(source: &str) -> Vec<&'static str> {
    codes_of(&diagnose(source))
}

/// Names and types a program gets wrong before the checker could: the resolver
/// answers these, and its report is what a fixture should read.
fn names_and_types(source: &str) -> Vec<&'static str> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", completed(source));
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
    let mut found = codes_of(&resolve(&parsed.program).diagnostics);
    found.extend(codes_of(&check(&mut parsed.program)));
    found
}

fn with_sums(source: &str) -> String {
    format!("{SUMS}{source}")
}

fn sums(source: &str) -> Vec<&'static str> {
    codes(&with_sums(source))
}

const CLEAN: Vec<&str> = Vec::<&str>::new();

#[test]
fn a_match_that_reaches_every_variant_is_clean() {
    assert_eq!(
        sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Circle(r) => { r * r },
        Shape::Rect { w, h } => { w * h },
        Shape::Empty => { 0.0 },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        ),
        CLEAN
    );
}

#[test]
fn a_wildcard_or_an_else_covers_whatever_the_arms_leave() {
    for tail in ["_ => { 0.0 },", "else => { 0.0 },"] {
        assert_eq!(
            sums(&format!(
                "fn area(shape: Shape) -> f32 {{
    match shape {{
        Shape::Circle(r) => {{ r * r }},
        {tail}
    }}
}}

fn main() {{
    println($\"{{}}\", area(Shape::Empty))
}}"
            )),
            CLEAN
        );
    }
}

#[test]
fn a_missing_variant_is_e0133_and_names_it() {
    let source = SUMS.to_string()
        + "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Circle(r) => { r * r },
        Shape::Empty => { 0.0 },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}";
    let found = diagnose(&source);
    assert_eq!(codes_of(&found), vec![dux_diag::code::NON_EXHAUSTIVE]);
    let message = &found[0].message;
    assert!(
        message.contains("non-exhaustive patterns") && message.contains("`Shape::Rect { .. }`"),
        "{message}"
    );
    assert!(
        found[0]
            .help
            .as_deref()
            .is_some_and(|help| help.contains("`Shape::Rect { .. } => panic(\"not yet\")`")),
        "the help says which arm to write: {:?}",
        found[0]
    );
    let at = found[0].span.expect("the fault carries a span").start as usize;
    assert_eq!(
        &source[at..at + 5],
        "match",
        "the `match` is where the fault lies"
    );
    assert!(
        found[0].help.is_some(),
        "the fault should say what to write instead"
    );
}

#[test]
fn a_guard_is_no_evidence_that_a_variant_is_handled() {
    assert_eq!(
        sums(
            "fn pick(code: Code) -> i32 {
    match code {
        Code::One if true => 1,
        Code::Two => 2,
    }
}

fn main() {
    println($\"{}\", pick(Code::One))
}"
        ),
        vec![dux_diag::code::NON_EXHAUSTIVE]
    );
    assert_eq!(
        sums(
            "fn pick(code: Code) -> i32 {
    match code {
        Code::One if true => 1,
        Code::Two if false => 2,
    }
}

fn main() {
    println($\"{}\", pick(Code::One))
}"
        ),
        vec![dux_diag::code::NON_EXHAUSTIVE]
    );
    assert_eq!(
        codes(
            "fn main() {
    n := 1
    match n {
        x if x > 0 => 1,
        _ => 0,
    }
}"
        ),
        CLEAN
    );
    assert_eq!(
        codes(
            "fn sign(n: i32) -> i32 {
    match n {
        x if x > \"0\" => 1,
        _ => 0,
    }
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn a_bool_must_be_matched_both_ways() {
    assert_eq!(
        codes(
            "fn flip(b: bool) -> bool {
    match b {
        true => false,
    }
}"
        ),
        vec![dux_diag::code::NON_EXHAUSTIVE]
    );
    assert_eq!(
        codes(
            "fn flip(b: bool) -> bool {
    match b {
        true => false,
        false => true,
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn a_number_needs_a_catch_all() {
    assert_eq!(
        codes(
            "fn sign(n: i32) -> i32 {
    match n {
        0 => 0,
    }
}"
        ),
        vec![dux_diag::code::NON_EXHAUSTIVE]
    );
    assert_eq!(
        codes(
            "fn sign(n: i32) -> i32 {
    match n {
        0 => 0,
        1 ..= 9 => 1,
        -8 ..= -1 => -1,
        _ => -2,
    }
}"
        ),
        CLEAN
    );
    assert_eq!(
        codes(
            "fn sign(n: i32) -> i32 {
    match n {
        \"x\" => 0,
        _ => 1,
    }
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn an_or_pattern_counts_every_alternative_it_lists() {
    assert_eq!(
        sums(
            "fn number(code: Code) -> i32 {
    match code {
        Code::One | Code::Two => 1,
    }
}

fn main() {
    println($\"{}\", number(Code::One))
}"
        ),
        CLEAN
    );
    assert_eq!(
        sums(
            "fn number(code: Code) -> i32 {
    match code {
        Code::One | Code::One => 1,
    }
}

fn main() {
    println($\"{}\", number(Code::One))
}"
        ),
        vec![dux_diag::code::NON_EXHAUSTIVE]
    );
}

#[test]
fn a_binder_takes_the_type_of_the_payload_it_sits_on() {
    assert_eq!(
        sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Circle(r) => { r * r },
        Shape::Rect { w, h } => { w * h },
        Shape::Empty => { 0.0 },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        ),
        CLEAN
    );
    assert_eq!(
        names_and_types(&with_sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Circle(r) => { r * r },
        Shape::Rect { w, h } => { w * h },
        Shape::Empty => { r },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        )),
        vec![dux_diag::code::UNDECLARED]
    );
    assert_eq!(
        sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Circle(r) => { r * r },
        Shape::Rect { w, h } => { w * h },
        Shape::Empty => { \"none\" },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn a_pattern_of_the_wrong_sum_type_is_refused() {
    assert_eq!(
        sums(
            "fn number(shape: Shape) -> i32 {
    match shape {
        Code::One => 1,
        _ => 0,
    }
}

fn main() {
    println($\"{}\", number(Shape::Empty))
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
    assert_eq!(
        sums(
            "fn number(shape: Shape) -> i32 {
    match shape {
        Shape::Ring => 1,
        _ => 0,
    }
}

fn main() {
    println($\"{}\", number(Shape::Empty))
}"
        ),
        vec![dux_diag::code::UNDECLARED]
    );
    assert_eq!(
        codes(
            "fn number(n: i32) -> i32 {
    match n {
        Code::One => 1,
        _ => 0,
    }
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn a_variant_makes_what_its_payload_declares() {
    assert_eq!(
        sums(
            "fn main() {
    shape := Shape::Circle(2.0)
    other: Shape = Shape::Rect { w: 1.0, h: 2.0 }
    println($\"{} {}\", shape, other)
}"
        ),
        CLEAN
    );
    assert_eq!(
        sums(
            "fn main() {
    shape := Shape::Circle(2.0, 3.0)
    println($\"{}\", shape)
}"
        ),
        vec![dux_diag::code::WRONG_ARITY]
    );
    assert_eq!(
        sums(
            "fn main() {
    shape := Shape::Circle(\"wide\")
    println($\"{}\", shape)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
    assert_eq!(
        sums(
            "fn main() {
    shape := Shape::Empty(1)
    println($\"{}\", shape)
}"
        ),
        vec![dux_diag::code::WRONG_ARITY]
    );
    assert_eq!(
        sums(
            "fn main() {
    shape := Shape::Rect { w: 1.0, h: 2.0, depth: 3.0 }
    println($\"{}\", shape)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn a_struct_pattern_takes_every_field_or_says_it_leaves_them() {
    assert_eq!(
        sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Rect { w, h } => { w * h },
        _ => { 0.0 },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        ),
        CLEAN
    );
    assert_eq!(
        sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Rect { w } => { w },
        _ => { 0.0 },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
    assert_eq!(
        sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Rect { w, .. } => { w },
        _ => { 0.0 },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        ),
        CLEAN
    );
    assert_eq!(
        sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Rect { w, depth } => { w },
        _ => { 0.0 },
    }
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH, dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn a_nested_pattern_reaches_through_a_payload() {
    assert_eq!(
        codes(
            "enum Level {
    Low(i32),
    High(string),
}

enum Item {
    Mark(Level),
    Bare,
}

fn value(item: Item) -> i32 {
    match item {
        Item::Mark(Level::Low(n)) => n,
        Item::Mark(Level::High(text)) => { text.len() as i32 },
        Item::Bare => 0,
    }
}

fn main() {
    println($\"{}\", value(Item::Mark(Level::Low(3))))
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes(
            "enum Level {
    Low(i32),
    High(string),
}

enum Item {
    Mark(Level),
}

fn value(item: Item) -> i32 {
    match item {
        Item::Mark(Level::Low(n)) => n,
        Item::Mark(Level::High(text)) => text,
    }
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn option_and_result_are_ordinary_predeclared_enums() {
    assert_eq!(
        codes(
            "fn half(n: i32) -> Option<i32> {
    if n % 2 == 0 {
        return Some(n / 2)
    }
    return None
}

fn main() {
    match half(4) {
        Some(half) => { println($\"{}\", half) },
        None => { println($\"nothing\") },
    }
    value: i32 = match half(3) {
        Some(half) => half,
        None => 0,
    }
    println($\"{}\", value)
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    value: i32 = match Some(1) {
        Some(n) => n,
        None => 0,
    }
    println($\"{}\", value)
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    value: i32 = match Some(\"text\") {
        Some(n) => n,
        None => 0,
    }
    println($\"{}\", value)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
    assert_eq!(
        codes(
            "fn main() {
    pick: Option<i32> = None
    println($\"{}\", pick)
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    pick: Option<i32> = Some(1)
    miss: Option<i32> = None
    println($\"{} {}\", pick, miss)
}"
        ),
        Vec::<&str>::new()
    );
}

#[test]
fn a_result_carries_two_arguments_and_arms_name_both() {
    assert_eq!(
        codes(
            "enum Why {
    Missing,
}

fn parse(text: string) -> Result<i32, Why> {
    if text.len() == 0 {
        return Err(Why::Missing)
    }
    return Ok(1)
}

fn main() {
    match parse(\"12\") {
        Ok(n) => { println($\"{}\", n) },
        Err(Why::Missing) => { println($\"empty\") },
    }
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes(
            "enum Why {
    Missing,
}

fn main() {
    answer: Why = match Ok(1) {
        Ok(n) => n,
        Err(why) => why,
    }
    println($\"{}\", answer)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn a_match_may_be_a_statement_and_its_arms_may_end_in_return() {
    assert_eq!(
        sums(
            "fn area(shape: Shape) -> f32 {
    match shape {
        Shape::Circle(r) => { return r * r },
        Shape::Rect { w, h } => { return w * h },
        Shape::Empty => { return 0.0 },
    }
    return 0.0
}

fn main() {
    println($\"{}\", area(Shape::Empty))
}"
        ),
        CLEAN
    );
}

#[test]
fn the_arms_of_a_match_expression_meet_at_one_type() {
    assert_eq!(
        sums(
            "fn main() {
    n := match Shape::Empty {
        Shape::Empty => 1,
        _ => \"one\",
    }
    println($\"{}\", n)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn a_pattern_head_binds_what_it_matches_and_scopes_it_to_the_body() {
    assert_eq!(
        codes(
            "fn main() {
    if Some(n) := lookup() {
        println($\"{}\", n)
    }
}

fn lookup() -> Option<i32> {
    return Some(1)
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        names_and_types(
            "fn main() {
    if Some(n) := lookup() {
        println($\"{}\", n)
    }
    println($\"{}\", n)
}

fn lookup() -> Option<i32> {
    return Some(1)
}"
        ),
        vec![dux_diag::code::UNDECLARED]
    );
    assert_eq!(
        codes(
            "fn main() {
    if Some(n) := lookup() {
        println($\"{}\", n)
    }
}

fn lookup() -> i32 {
    return 1
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
    assert_eq!(
        codes(
            "fn main() {
    for Some(n) := lookup() {
        println($\"{}\", n)
    }
}

fn lookup() -> Option<i32> {
    return Some(1)
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    if Ok(n) := lookup() {
        println($\"{}\", n)
    }
}

fn lookup() -> Option<i32> {
    return Some(1)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn an_arm_reaches_no_further_than_its_own_pattern() {
    assert_eq!(
        sums(
            "fn depth(o: Option<Option<i32>>) -> i32 {
    match o {
        Some(Some(x)) => { x },
        None => { 0 },
    }
}"
        ),
        vec![dux_diag::code::NON_EXHAUSTIVE]
    );
}

#[test]
fn a_hole_inside_a_variant_is_spelled_the_way_a_pattern_spells_it() {
    let found = diagnose(&completed(
        "fn depth(o: Option<Option<i32>>) -> i32 {
    match o {
        Some(Some(x)) => { x },
        None => { 0 },
    }
}",
    ));
    assert_eq!(codes_of(&found), vec![dux_diag::code::NON_EXHAUSTIVE]);
    assert!(
        found[0].message.contains("`Option::Some(None)`"),
        "{}",
        found[0].message
    );
}

#[test]
fn every_arm_of_a_nested_pair_is_exhaustive() {
    assert_eq!(
        sums(
            "fn depth(o: Option<Option<i32>>) -> i32 {
    match o {
        Some(Some(x)) => { x },
        Some(None) => { 0 },
        None => { -1 },
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn a_wildcard_inside_a_variant_closes_it() {
    assert_eq!(
        sums(
            "fn depth(o: Option<Option<i32>>) -> i32 {
    match o {
        Some(_) => { 1 },
        None => { 0 },
    }
}"
        ),
        CLEAN
    );
    assert_eq!(
        sums(
            "fn depth(o: Option<Option<i32>>) -> i32 {
    match o {
        Some(x) => { 1 },
        None => { 0 },
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn the_result_of_a_result_is_two_trees_deep() {
    assert_eq!(
        sums(
            "fn score(o: Result<Result<i32, i32>, i32>) -> i32 {
    match o {
        Ok(Ok(n)) => { n },
        Err(e) => { e },
    }
}"
        ),
        vec![dux_diag::code::NON_EXHAUSTIVE]
    );
    assert_eq!(
        sums(
            "fn score(o: Result<Result<i32, i32>, i32>) -> i32 {
    match o {
        Ok(Ok(n)) => { n },
        Ok(Err(e)) => { e },
        Err(e) => { e },
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn or_patterns_and_binders_close_what_a_single_arm_leaves_open() {
    assert_eq!(
        sums(
            "fn depth(o: Option<Option<i32>>) -> i32 {
    match o {
        Some(Some(x)) | Some(None) => { 1 },
        None => { 0 },
    }
}"
        ),
        CLEAN
    );
    assert_eq!(
        sums(
            "fn score(o: Result<Result<i32, i32>, i32>) -> i32 {
    match o {
        Ok(_) => { 1 },
        Err(_) => { 0 },
    }
}"
        ),
        CLEAN
    );
}

const CARRIED: &str = "enum Colour {
    Red,
    Green,
}

enum Boxed {
    Number(f64),
    Flag(bool),
    Pair(Colour, Colour),
    Rect { w: f64, h: f64 },
    Nothing,
}
";

fn carried(source: &str) -> Vec<&'static str> {
    codes(&format!("{CARRIED}{source}"))
}

fn one_carried(source: &str) -> Vec<Diagnostic> {
    diagnose(&format!("{CARRIED}{source}"))
}

#[test]
fn a_number_tested_inside_a_variant_owes_every_number_it_holds() {
    let found = one_carried(
        "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Number(1.0) => { 0 },
        Boxed::Flag(true) => { 1 },
        Boxed::Flag(false) => { 2 },
        Boxed::Pair(_, _) => { 3 },
        Boxed::Rect { .. } => { 4 },
        Boxed::Nothing => { 5 },
    }
}",
    );
    assert_eq!(codes_of(&found), vec![dux_diag::code::NON_EXHAUSTIVE]);
    assert!(
        found[0].message.contains("`Boxed::Number(_)`"),
        "{}",
        found[0].message
    );
    assert!(
        found[0]
            .help
            .as_deref()
            .is_some_and(|help| help.contains("`Boxed::Number(_) => panic(\"not yet\")`")),
        "{:?}",
        found[0].help
    );
    assert_eq!(
        carried(
            "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Number(1.0) | Boxed::Number(2.0) => { 0 },
        Boxed::Flag(true) => { 1 },
        Boxed::Flag(false) => { 2 },
        Boxed::Pair(_, _) => { 3 },
        Boxed::Rect { .. } => { 4 },
        Boxed::Nothing => { 5 },
    }
}"
        ),
        vec![dux_diag::code::NON_EXHAUSTIVE]
    );
}

#[test]
fn a_thing_left_to_a_wildcard_owes_nothing() {
    assert_eq!(
        carried(
            "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Number(_) => { 0 },
        Boxed::Flag(true) => { 1 },
        Boxed::Flag(false) => { 2 },
        Boxed::Pair(_, _) => { 3 },
        Boxed::Rect { .. } => { 4 },
        Boxed::Nothing => { 5 },
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn a_bool_a_variant_carries_owes_the_value_nobody_named() {
    let found = one_carried(
        "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Flag(true) => { 0 },
        Boxed::Number(_) => { 1 },
        Boxed::Pair(_, _) => { 2 },
        Boxed::Rect { .. } => { 3 },
        Boxed::Nothing => { 4 },
    }
}",
    );
    assert_eq!(codes_of(&found), vec![dux_diag::code::NON_EXHAUSTIVE]);
    assert!(
        found[0].message.contains("`Boxed::Flag(false)`"),
        "{}",
        found[0].message
    );
    assert_eq!(
        carried(
            "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Flag(true) => { 0 },
        Boxed::Flag(false) => { 1 },
        Boxed::Number(_) => { 2 },
        Boxed::Pair(_, _) => { 3 },
        Boxed::Rect { .. } => { 4 },
        Boxed::Nothing => { 5 },
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn a_field_tested_by_name_owes_the_values_it_holds() {
    let found = one_carried(
        "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Rect { w: 1.0, .. } => { 0 },
        Boxed::Number(_) => { 1 },
        Boxed::Flag(true) => { 2 },
        Boxed::Flag(false) => { 3 },
        Boxed::Pair(_, _) => { 4 },
        Boxed::Nothing => { 5 },
    }
}",
    );
    assert_eq!(codes_of(&found), vec![dux_diag::code::NON_EXHAUSTIVE]);
    assert!(
        found[0].message.contains("`Boxed::Rect { w: _, .. }`"),
        "{}",
        found[0].message
    );
    assert_eq!(
        carried(
            "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Rect { w: _, h: _ } => { 0 },
        Boxed::Number(_) => { 1 },
        Boxed::Flag(true) => { 2 },
        Boxed::Flag(false) => { 3 },
        Boxed::Pair(_, _) => { 4 },
        Boxed::Nothing => { 5 },
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn one_value_of_a_field_of_several_owes_the_other() {
    let found = one_carried(
        "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Pair(Colour::Red, _) => { 0 },
        Boxed::Number(_) => { 1 },
        Boxed::Flag(true) => { 2 },
        Boxed::Flag(false) => { 3 },
        Boxed::Rect { .. } => { 4 },
        Boxed::Nothing => { 5 },
    }
}",
    );
    assert_eq!(codes_of(&found), vec![dux_diag::code::NON_EXHAUSTIVE]);
    assert!(
        found[0].message.contains("`Boxed::Pair(Green, _)`"),
        "{}",
        found[0].message
    );
    assert_eq!(
        carried(
            "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Pair(Colour::Red, _) => { 0 },
        Boxed::Pair(Colour::Green, _) => { 1 },
        Boxed::Number(_) => { 2 },
        Boxed::Flag(true) => { 3 },
        Boxed::Flag(false) => { 4 },
        Boxed::Rect { .. } => { 5 },
        Boxed::Nothing => { 6 },
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn a_combination_of_two_things_is_not_walked() {
    assert_eq!(
        carried(
            "enum Both {
    Flags(bool, bool),
}

fn size(b: Both) -> i32 {
    match b {
        Both::Flags(true, true) => { 0 },
        Both::Flags(true, false) => { 1 },
        Both::Flags(false, true) => { 2 },
        Both::Flags(false, false) => { 3 },
    }
}"
        ),
        CLEAN
    );
}

#[test]
fn a_variant_that_carries_things_is_written_as_a_pattern_in_its_own_right() {
    let found = one_carried(
        "fn size(b: Boxed) -> i32 {
    match b {
        Boxed::Nothing => { 0 },
    }
}",
    );
    assert_eq!(codes_of(&found), vec![dux_diag::code::NON_EXHAUSTIVE]);
    assert!(
        found[0]
            .message
            .contains("`Boxed::Number(_)`, `Boxed::Flag(_)`"),
        "{}",
        found[0].message
    );
}
