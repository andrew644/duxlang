use dux_diag::Diagnostic;
use dux_hir::{check, resolve};
use dux_source::SourceMap;
use std::path::PathBuf;

const EXAMPLE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../example");

/// Every Dux source under a directory, deepest last. A program is a directory
/// and the file it is named for, so the review samples are one level down from
/// where they used to sit.
fn dux_files(dir: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut walking: Vec<PathBuf> = vec![PathBuf::from(dir)];
    while let Some(directory) = walking.pop() {
        for entry in std::fs::read_dir(&directory)
            .unwrap_or_else(|e| panic!("{} is readable: {e}", directory.display()))
            .flatten()
        {
            let path = entry.path();
            if path.is_dir() {
                walking.push(path);
            } else if path.extension().is_some_and(|end| end == "dux") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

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
    // The compiler proper lifts a `fn` written where a value goes before
    // any name is read; a checker test that means to see what the compiler
    // sees settles the same functions into place first.
    parsed.program.lift_closures();
    let resolved = resolve(&parsed.program);
    assert!(
        resolved.diagnostics.is_empty(),
        "checker fixtures must resolve cleanly first: {:?}",
        resolved.diagnostics
    );
    check(&mut parsed.program)
}

fn codes(source: &str) -> Vec<&'static str> {
    diagnose(source).iter().map(|d| d.code).collect()
}

#[test]
fn a_clean_program_typechecks_without_a_word() {
    assert_eq!(
        codes(
            "const KI = 1024

fn area(w: f64, h: f64) -> f64 {
    return w * h
}

fn main() {
    page: usize = KI + 1
    scale := 2
    total := 0
    for i := 0, i < 8, i += 1 {
        total += i * scale
    }
    wide := 1
    wider: i64 = wide
    bytes := wide as u8
    println($\"{} {} {} {} {}\", page, total, wider, bytes, area(2.0, 3.0))
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn an_implicit_lossy_conversion_is_e0200_and_names_as() {
    let diagnostics = diagnose(
        "fn main() {
    wide: i64 = 1
    narrow: i8 = 0
    narrow = wide
}
",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0200"]);
    assert!(
        diagnostics[0]
            .help
            .as_deref()
            .is_some_and(|help| help.contains("as i8")),
        "{:?}",
        diagnostics[0]
    );
    assert!(diagnostics[0].message.contains("for free"));
}

#[test]
fn a_lossless_widening_is_free() {
    assert_eq!(
        codes(
            "fn main() {
    small: u16 = 7
    medium := small
    wide: i64 = small
    real: f64 = small
    println($\"{} {} {}\", medium, wide, real)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn signed_never_widens_into_unsigned_for_free() {
    assert_eq!(
        codes(
            "fn main() {
    s: i32 = 1
    u: u32 = s
    println($\"{}\", u)
}
"
        ),
        vec!["E0200"]
    );
    assert_eq!(
        codes(
            "fn main() {
    s: i32 = 1
    u: u32 = s as u32
    println($\"{}\", u)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn an_argument_that_does_not_fit_its_parameter_is_reported() {
    assert_eq!(
        codes(
            "fn takes(s: string) { return }

fn main() {
    takes(42)
}
"
        ),
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "fn half(x: f64) -> f64 {
    return x / 2.0
}

fn main() {
    println($\"{}\", half(3))
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn a_return_that_does_not_fit_the_signature_is_reported() {
    assert_eq!(
        codes(
            "fn count() -> i32 {
    return \"many\"
}

fn main() {
    println($\"{}\", count())
}
"
        ),
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "fn shout() {
    return \"noisy\"
}

fn main() {
    shout()
}
"
        ),
        vec!["E0201"]
    );
}

#[test]
fn a_literal_out_of_range_for_its_target_is_e0204() {
    assert_eq!(
        codes(
            "fn main() {
    small: u8 = 300
    println($\"{}\", small)
}
"
        ),
        vec!["E0204"]
    );
    assert_eq!(
        codes(
            "fn main() {
    signed: i8 = -128
    println($\"{}\", signed)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    signed: i8 = -129
    println($\"{}\", signed)
}
"
        ),
        vec!["E0204"]
    );
}

#[test]
fn a_condition_that_is_not_bool_is_e0202() {
    assert_eq!(
        codes(
            "fn main() {
    n := 1
    if n {
        println(\"x\")
    }
}
"
        ),
        vec!["E0202"]
    );
    assert_eq!(
        codes(
            "fn main() {
    n := 1
    if n == 1 {
        println(\"x\")
    }
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn flag() {
    return
}

fn main() {
    for flag() {
        println(\"x\")
    }
}
"
        ),
        vec!["E0202"]
    );
}

#[test]
fn logical_operators_demand_bool_operands() {
    assert_eq!(
        codes(
            "fn main() {
    ok := true
    if ok && 1 {
        println(\"x\")
    }
}
"
        ),
        vec!["E0202"]
    );
    assert_eq!(
        codes(
            "fn main() {
    ok := true
    if ok && !ok {
        println(\"x\")
    }
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn assigning_to_a_const_is_e0203() {
    let diagnostics = diagnose(
        "const MAX: i32 = 10

fn main() {
    MAX = 3
}
",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0203"]);
    assert!(
        diagnostics[0]
            .message
            .contains("cannot assign to `MAX`: it is a `const`"),
        "{:?}",
        diagnostics[0]
    );
}

#[test]
fn arithmetic_on_values_that_are_not_numbers_is_e0201() {
    assert_eq!(
        codes(
            "fn main() {
    a := \"x\"
    b := 1
    c := a + b
    println($\"{}\", c)
}
"
        ),
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "fn main() {
        t := true
        u := true
        v := t + u
        println($\"{}\", v)
}
"
        ),
        vec!["E0201"]
    );
}

#[test]
fn string_concatenation_is_typed_and_string_ordering_is_not() {
    assert_eq!(
        codes(
            "fn main() {
    path := \"/usr/\" + \"dux\"
    println($\"{}\", path)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    a := \"a\"
    b := \"b\"
    if a < b {
        println(\"x\")
    }
}
"
        ),
        vec!["E0201"]
    );
}

#[test]
fn mixed_numeric_operands_meet_at_the_common_type() {
    assert_eq!(
        codes(
            "fn main() {
    a: u8 = 1
    b: i32 = 2
    c := a + b
    d: i32 = c
    println($\"{}\", d)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    big: u64 = 1
    small: u8 = 2
    c := big + small
    d: u64 = c
    println($\"{}\", d)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn untyped_constants_adapt_to_the_target_through_arithmetic() {
    assert_eq!(
        codes(
            "const KI = 1024

fn main() {
    page: usize = KI + 1
    half := KI / 2
    println($\"{} {}\", page, half)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn the_arms_of_an_if_value_must_agree() {
    assert_eq!(
        codes(
            "fn main() {
    c := true
    x := if c { 1 } else { \"two\" }
    println($\"{}\", x)
}
"
        ),
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "fn main() {
    c := true
    x := if c { 1 } else { 2 }
    y := if c { 1 } else { 2.5 }
    z := if c { \"a\" } else { \"b\" }
    println($\"{} {} {}\", x, y, z)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn struct_fields_are_checked_at_the_literal() {
    assert_eq!(
        codes(
            "struct Point {
    x: i32,
    y: i32,
}

fn main() {
    p := Point { x: 1, y: \"high\" }
    println($\"{}\", p.x)
}
"
        ),
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "struct Point {
    x: i32,
    y: i32,
}

fn origin() -> Point {
    return Point { x: 0, y: 0 }
}

fn main() {
    p := origin()
    println($\"{}\", p.y)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn a_field_of_a_record_that_does_not_exist_is_reported_once_per_use() {
    assert_eq!(
        codes(
            "struct Point {
    x: i32,
    y: i32,
}

fn main() {
    p := Point { x: 1, y: 2 }
    p.z = 3
    println($\"{}\", p.w)
}
"
        ),
        vec!["E0201", "E0201"]
    );
}

#[test]
fn a_record_field_is_assigned_a_value_of_its_own_type() {
    assert_eq!(
        codes(
            "struct Window {
    title: string,
    width: i32,
}

fn main() {
    w := Window { title: \"dux\", width: 8 }
    w.title = \"duxlang\"
    w.width += 2
    println($\"{} {}\", w.title, w.width)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "struct Window {
    title: string,
    width: i32,
}

fn main() {
    w := Window { title: \"dux\", width: 8 }
    w.title = 8
    println($\"{}\", w.title)
}
"
        ),
        vec!["E0201"]
    );
}

#[test]
fn a_record_nested_in_a_record_keeps_its_own_fields() {
    assert_eq!(
        codes(
            "struct Vec3 {
    x: f32,
    y: f32,
}

struct AABB {
    min: Vec3,
    max: Vec3,
}

fn main() {
    box := AABB { min: Vec3 { x: 0.0, y: 0.0 }, max: Vec3 { x: 1.0, y: 1.0 } }
    edge: f32 = box.max.x
    wide: f64 = edge
    box.min.y = 3.0
    println($\"{} {}\", wide, box.min.y)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "struct Vec3 {
    x: f32,
    y: f32,
}

struct AABB {
    min: Vec3,
    max: Vec3,
}

fn main() {
    box := AABB { min: Vec3 { x: 0.0, y: 0.0 }, max: Vec3 { x: 1.0, y: 1.0 } }
    box.max.x = \"east\"
    box.min = 2.0
    println($\"{}\", box.max.x)
}
"
        ),
        vec!["E0201", "E0201"]
    );
}

#[test]
fn indexing_an_array_yields_its_element_type() {
    assert_eq!(
        codes(
            "fn main() {
    dims: [i32, 3] = [1, 2, 3]
    n := dims[0]
    wide: i64 = n
    s := \"text\"
    b := s[0] == \"x\"
    println($\"{} {}\", wide, b)
}
"
        ),
        vec!["E0201"]
    );
}

#[test]
fn opaque_types_silence_every_rule_they_touch() {
    assert_eq!(
        codes(
            "extern \"C\" {
    fn c_string() -> *c_char
}

fn main() {
    p := c_string()
    p += 1
    q: *c_char = p
    if q == None {
        println(\"null\")
    }
}
"
        ),
        Vec::<&'static str>::new()
    );
}

fn codes_of(diagnostics: &[Diagnostic]) -> Vec<&'static str> {
    diagnostics.iter().map(|d| d.code).collect()
}

/// The programs of a directory: each is a directory holding the file it is
/// named for, and a build reads the whole directory at once.
fn programs(dir: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = dux_files(dir)
        .into_iter()
        .filter(|path| {
            path.file_stem().is_some_and(|stem| {
                stem == path
                    .parent()
                    .and_then(|p| p.file_name())
                    .unwrap_or_default()
            })
        })
        .collect();
    found.sort();
    found
}

#[test]
// The examples lean on `std`: a slot in `std/algo` is what answers a
// closure written without its types, so the corpus is read the way the
// compiler reads it — imports and all — rather than file by file.
fn the_normative_corpus_typechecks_without_a_single_diagnostic() {
    let mut offenders = Vec::new();
    for path in programs(EXAMPLE_DIR) {
        let analyzed = match dux_driver::analyze(&path) {
            Ok(analyzed) => analyzed,
            Err(failure) => {
                offenders.push(format!(
                    "{}: the compiler could not be run over it",
                    path.file_stem().unwrap().to_string_lossy()
                ));
                let _ = failure;
                continue;
            }
        };
        // A milestone gap is not a verdict (DESIGN: `E0007` is valid Dux this
        // build cannot compile yet): a file that only says "not yet" is silent.
        let blocking: Vec<&Diagnostic> = analyzed
            .diagnostics
            .iter()
            .filter(|d| {
                d.severity == dux_diag::Severity::Error
                    && d.code != dux_diag::code::UNSUPPORTED_IN_BUILD
            })
            .collect();
        if !blocking.is_empty() {
            offenders.push(format!(
                "{}: {:?}",
                path.file_stem().unwrap().to_string_lossy(),
                blocking
                    .iter()
                    .map(|d| (d.code, d.message.clone()))
                    .collect::<Vec<_>>()
            ));
        }
    }
    assert!(
        offenders.is_empty(),
        "the checker must stay silent on the review samples:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn a_pointer_carries_its_target() {
    assert_eq!(
        codes(
            "fn main() {
    n: i32 = 1
    p := &n
    *p = 2
    wide: i64 = *p
    p += 1
    println($\"{}\", wide)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    n: i32 = 1
    p := &n
    *p = \"text\"
    println($\"{}\", *p)
}
"
        ),
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "fn main() {
    n: i32 = 1
    wide: i64 = 2
    p := &n
    q: *i64 = p
    println($\"{} {}\", *p, *q)
}
"
        ),
        vec!["E0200"]
    );
    assert_eq!(
        codes(
            "fn main() {
    n: i32 = 1
    p := &n
    bits: rawptr = p
    println($\"{}\", *bits)
}
"
        ),
        vec!["E0200"]
    );
}

#[test]
fn a_field_reached_through_a_pointer_is_the_targets_field() {
    assert_eq!(
        codes(
            "struct Vec3 {
    x: f32,
}

fn main() {
    v := Vec3 { x: 1.0 }
    p := &v
    p.x = 2.0
    wide: f64 = p.x
    p.z = 3.0
    println($\"{}\", wide)
}
"
        ),
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "struct Vec3 {
    x: f32,
}

fn main() {
    v := Vec3 { x: 1.0 }
    p := &v
    p.x = 2.0
    println($\"{}\", p.x)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

const VEC3: &str = "struct Vec3 {
    x: f32,
}

impl Vec3 {
    fn doubled(self) -> f32 {
        return self.x + self.x
    }

    fn scale(self: *Vec3, k: f32) {
        self.x *= k
    }
}
";

#[test]
fn a_method_finds_its_receiver_through_a_pointer() {
    assert_eq!(
        codes(&format!(
            "{VEC3}
fn main() {{
    v := Vec3 {{ x: 1.0 }}
    p := &v
    p.scale(2.0)
    wide: f64 = p.doubled()
    println($\"{{}}\", wide)
}}
"
        )),
        Vec::<&'static str>::new()
    );
}

#[test]
fn a_method_call_is_checked_against_the_methods_signature() {
    assert_eq!(
        codes(&format!(
            "{VEC3}
fn main() {{
    v := Vec3 {{ x: 1.0 }}
    v.scale(\"two\")
    println($\"{{}}\", v.x)
}}
"
        )),
        vec!["E0201"]
    );
    assert_eq!(
        codes(&format!(
            "{VEC3}
fn main() {{
    v := Vec3 {{ x: 1.0 }}
    v.scale(2.0, 3.0)
    println($\"{{}}\", v.x)
}}
"
        )),
        vec!["E0112"]
    );
}

#[test]
fn a_method_the_record_does_not_have_is_named() {
    let found = diagnose(&format!(
        "{VEC3}
fn main() {{
    v := Vec3 {{ x: 1.0 }}
    println($\"{{}}\", v.nope())
}}
"
    ));
    assert_eq!(
        found.iter().map(|d| d.code).collect::<Vec<&'static str>>(),
        vec!["E0110"]
    );
    assert!(
        found[0]
            .message
            .contains("no method `nope` found for `Vec3`"),
        "{:?}",
        found[0]
    );
    assert!(
        found[0]
            .note
            .as_deref()
            .is_some_and(|note| note.contains("impl Vec3")),
        "{:?}",
        found[0]
    );
}

#[test]
fn a_method_the_sum_type_does_not_have_is_named() {
    let found = diagnose(
        "package main
fn main() {
    held := Some(1)
    println($\"{}\", held.nope())
}",
    );
    assert_eq!(
        found.iter().map(|d| d.code).collect::<Vec<&'static str>>(),
        vec!["E0110"],
        "a call no `impl` declares is named, not answered with a hole"
    );
    assert!(
        found[0]
            .message
            .contains("no method `nope` found for `Option`"),
        "{:?}",
        found[0]
    );
}

#[test]
fn self_is_the_record_or_a_pointer_to_it() {
    assert_eq!(
        codes(
            "struct Vec3 {
    x: f32,
}

impl Vec3 {
    fn via_pointer(self: *Vec3) -> f32 {
        self.x = 1.0
        return self.x
    }

    fn via_copy(self) -> f32 {
        self.x = 2.0
        return self.x
    }
}

fn main() {
    v := Vec3 { x: 0.0 }
    v.via_pointer()
    println($\"{}\", v.via_copy())
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn an_array_is_a_slice_that_knows_its_own_length() {
    assert_eq!(
        codes(
            "fn take(xs: []i32) -> i64 {
    return xs.len() as i64
}

fn main() {
    dims: [i32, 4] = [10, 20, 30, 40]
    window: []i32 = &dims
    middle := &dims[1..3]
    println($\"{} {} {} {} {}\", take(dims), window.len(), middle.len(), window[0], middle[1])
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    dims: [i32, 2] = [1, 2]
    window: []i64 = &dims
    println($\"{}\", window.len())
}
"
        ),
        // The element type is not a conversion away; it is simply another type.
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "fn main() {
    dims: [i32, 2] = [1, 2]
    window: []i32 = &dims
    wide: i64 = window[\"one\"]
    println($\"{}\", wide)
}
"
        ),
        vec!["E0201"]
    );
}

#[test]
fn a_slice_elements_type_flows_through_indexing_and_loops() {
    assert_eq!(
        codes(
            "struct Vec3 {
    x: f32,
}

fn main() {
    points: [Vec3, 2] = [Vec3 { x: 1.0 }, Vec3 { x: 2.0 }]
    view: []Vec3 = &points
    for p in view {
        p.x = 3.0
    }
    wide: f64 = view[0]
    println($\"{}\", wide)
}
"
        ),
        vec!["E0201"]
    );
    assert_eq!(
        codes(
            "struct Vec3 {
    x: f32,
}

fn main() {
    points: [Vec3, 2] = [Vec3 { x: 1.0 }, Vec3 { x: 2.0 }]
    view: []Vec3 = &points
    for i, p in view {
        println($\"{} {}\", i, p.x)
    }
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn make_and_makes_carry_their_element_type() {
    assert_eq!(
        codes(
            "package main
fn main() {
    p := make(i32)
    *p = 7
    xs := makes(i32, 4)
    xs[0] = 1
    total: i32 = *p + xs[0]
    println($\"{}\", total)
    free(p)
    free(xs)
}"
        ),
        Vec::<&str>::new()
    );
}

#[test]
fn a_heap_pointer_is_a_pointer_with_a_target() {
    assert_eq!(
        codes(
            "package main
fn main() {
    p := make(i32)
    println($\"{}\", *p)
    q := p as rawptr
    println($\"{}\", 1)
    free(p)
}"
        ),
        Vec::<&str>::new()
    );
    let found = codes(
        "package main
fn main() {
    p := make(i32)
    *p = \"text\"
}",
    );
    assert_eq!(found, vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn context_is_an_ordinary_name_a_function_can_read_and_rebind() {
    assert_eq!(
        codes(
            "package main
fn uses() {
    outer := context
    context = outer
}
fn main() {
    uses()
}"
        ),
        Vec::<&str>::new()
    );
}

#[test]
fn a_program_may_declare_its_own_prelude_names() {
    assert_eq!(
        codes(
            "package main
fn make() -> i32 {
    return 1
}
fn main() {
    println($\"{}\", make())
}"
        ),
        Vec::<&str>::new()
    );
}

#[test]
fn text_joins_and_compares_as_one_type() {
    assert_eq!(
        codes(
            "package main
fn main() {
    a := \"ab\"
    b := \"cd\"
    whole: string = a + b
    same: bool = a == b
    different: bool = a != whole
    println($\"{} {} {}\", whole.len(), same, different)
}"
        ),
        Vec::<&str>::new()
    );
    let found = codes(
        "package main
fn main() {
    a := \"ab\"
    n := a + 1
}",
    );
    assert_eq!(found, vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn a_string_index_is_a_byte_and_a_subslice_is_text() {
    assert_eq!(
        codes(
            "package main
fn main() {
    text := \"hello\"
    first: u8 = text[1]
    head: string = text[0..2]
    println($\"{} {}\", first, head.len())
}"
        ),
        Vec::<&str>::new()
    );
    let found = codes(
        "package main
fn main() {
    text := \"hello\"
    n: bool = text[0]
}",
    );
    assert_eq!(found, vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn runes_decode_into_a_view_over_the_code_points() {
    assert_eq!(
        codes(
            "package main
fn main() {
    text := \"héllo\"
    runes := text.runes()
    count: usize = runes.len()
    second: rune = runes[1]
    for r in runes {
        print($\"{r}\")
    }
    println($\"{count} {second}\")
    free(runes)
}"
        ),
        Vec::<&str>::new()
    );
    let found = codes(
        "package main
fn main() {
    text := \"hello\"
    bad: bool = text.runes()
}",
    );
    assert_eq!(found, vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn bytes_reach_text_for_free_and_text_gives_up_its_address() {
    assert_eq!(
        codes(
            "package main
fn echo(text: string) {
    println(text)
}
fn main() {
    echo(c\"bytes\")
    where_ := \"text\" as rawptr
    println($\"{}\", 1)
}"
        ),
        Vec::<&str>::new()
    );
    let found = codes(
        "package main
fn main() {
    n: i32 = \"text\"
}",
    );
    assert_eq!(found, vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn a_c_string_is_bytes_not_text() {
    assert_eq!(
        codes(
            "package main
fn main() {
    text := c\"bytes\"
    where_: rawptr = text
    println($\"{}\", 1)
}"
        ),
        Vec::<&str>::new()
    );
    let found = codes(
        "package main
fn main() {
    text := \"text\"
    where_: rawptr = text
}",
    );
    assert_eq!(
        found,
        vec![dux_diag::code::TYPE_MISMATCH],
        "a string keeps its address behind an `as`"
    );
}

#[test]
fn a_method_called_on_the_type_reads_the_generic_body_at_that_instantiation() {
    assert_eq!(
        codes(
            "struct Bag<T> {
    items: []T,
    count: usize,
}

impl Bag<T> {
    fn empty() -> Bag<T> {
        return Bag<T> { items: makes(T, 4), count: 0 }
    }

    fn put(self: *Bag<T>, value: T) {
        self.items[self.count] = value
        self.count += 1
    }

    fn take(self: *Bag<T>) -> Option<T> {
        if self.count == 0 {
            return None
        }
        self.count -= 1
        return Some(self.items[self.count])
    }
}

fn main() {
    bag := Bag<i32>.empty()
    bag.put(1)
    bag.put(2)
    if Some(v) := bag.take() {
        println($\"{}\", v)
    }
    text := Bag<string>.empty()
    text.put(\"dux\")
    taken := match text.take() {
        Some(v) => v,
        None => \"?\",
    }
    println($\"{}\", taken)
}
"
        ),
        Vec::<&'static str>::new()
    );
}

#[test]
fn a_method_called_on_the_type_checks_its_arguments_through_the_instantiation() {
    assert_eq!(
        codes(
            "struct Bag<T> {
    items: []T,
    count: usize,
}

impl Bag<T> {
    fn empty() -> Bag<T> {
        return Bag<T> { items: makes(T, 4), count: 0 }
    }

    fn put(self: *Bag<T>, value: T) {
        self.items[self.count] = value
        self.count += 1
    }
}

fn main() {
    bag := Bag<i32>.empty()
    bag.put(\"not an i32\")
}
"
        ),
        vec![dux_diag::code::TYPE_MISMATCH]
    );
}

#[test]
fn hash_answers_an_integer_and_nothing_else_adopts_it_for_free() {
    assert_eq!(
        codes(
            "fn main() {
    slot := hash(\"hp\")
    where: usize = slot % 8
    println($\"{}\", where)
}
"
        ),
        Vec::<&'static str>::new()
    );
    assert_eq!(
        codes(
            "fn main() {
    small: i8 = hash(\"hp\")
    println($\"{}\", small)
}
"
        ),
        vec![dux_diag::code::LOSSY_CONVERSION]
    );
}

#[test]
fn c_long_double_widens_for_free_and_narrows_by_written_as() {
    let widening = "package main
extern \"C\" {
    fn wide(x: c_long_double) -> c_long_double
}
fn main() {
    scale: c_long_double = 0.5
    half := wide(2.25)
    back := half as f64
    println($\"{}\", back)
}";
    let found = codes(widening);
    assert!(
        found.is_empty(),
        "every IEEE float fits C's widest one for free (D25): {found:?}"
    );

    let narrowing = "package main
extern \"C\" {
    fn wide(x: c_long_double) -> c_long_double
}
fn main() {
    up := wide(1.5)
    down: f64 = up
    println($\"{}\", down)
}";
    assert!(
        codes(narrowing).contains(&dux_diag::code::LOSSY_CONVERSION),
        "the wide float does not shrink into an `f64` for free"
    );
}

#[test]
fn c_integers_are_their_own_types() {
    let source = "package main
extern \"C\" {
    fn take(n: c_int) -> c_int
}
fn main() {
    w: c_long = 40000
    plain: i32 = 1
    take(plain)
    big: i64 = w as i64
    back: c_ulong = big as c_ulong
}";
    let found = codes(source);
    assert!(
        found.contains(&dux_diag::code::LOSSY_CONVERSION),
        "an `i32` is not a `c_int` for free, even where widths agree (D18): {found:?}"
    );
}

#[test]
fn untyped_literals_adopt_the_c_type_the_declaration_names() {
    let adopting = "package main
extern \"C\" {
    fn take(n: c_int) -> c_int
    fn byte(b: c_uchar) -> c_uchar
}
fn main() {
    take(7)
    byte(255)
}";
    assert!(
        codes(adopting).is_empty(),
        "in-range literals fit: {:?}",
        codes(adopting)
    );

    let beyond = "package main
extern \"C\" {
    fn byte(b: c_uchar) -> c_uchar
}
fn main() { byte(256) }";
    assert!(
        codes(beyond).contains(&dux_diag::code::LITERAL_OUT_OF_RANGE),
        "256 does not reach a `c_uchar`"
    );
}

#[test]
fn c_text_literals_take_the_pointer_shape_the_slot_asks_for() {
    let source = "package main
extern \"C\" {
    fn open(path: *c_char) -> c_int
    fn time(what: Option<*c_long>) -> c_long
}
fn main() {
    open(c\"slot.bin\")
    time(None)
    time(c\"not a pointer slot\")
}";
    let found = codes(source);
    assert!(
        !found.contains(&dux_diag::code::LOSSY_CONVERSION)
            && !found.contains(&dux_diag::code::TYPE_MISMATCH),
        "`c\"..\"` is an address the program wrote down: {found:?}"
    );
}

#[test]
fn strings_cross_to_c_pointers_but_not_to_dux_ones() {
    let to_c = "package main
extern \"C\" {
    fn strlen(s: *c_char) -> usize
}
fn main() { text := \"dux\"; strlen(text) }";
    assert!(
        codes(to_c).is_empty(),
        "a `string` crosses as its bytes: {:?}",
        codes(to_c)
    );

    let to_dux = "package main
fn takes(p: *c_char) { return }
fn main() { text := \"dux\"; takes(text) }";
    assert!(
        codes(to_dux).contains(&dux_diag::code::TYPE_MISMATCH),
        "away from the boundary a `string` is not a pointer"
    );
}

#[test]
fn arguments_past_a_c_declaration_are_the_callees_to_interpret() {
    let source = "package main
extern \"C\" {
    fn printf(fmt: *c_char) -> c_int
}
fn main() {
    printf(c\"%d %s\", 42, \"word\")
    printf(42)
}";
    let found = codes(source);
    assert!(
        !found.contains(&dux_diag::code::WRONG_ARITY),
        "the written list is a floor, not a ceiling: {found:?}"
    );
    assert!(
        found.contains(&dux_diag::code::LOSSY_CONVERSION)
            || found.contains(&dux_diag::code::TYPE_MISMATCH),
        "a fixed slot still checks: {found:?}"
    );
}

#[test]
fn tuples_check_element_wise_and_positionally() {
    let clean = "fn shift(pair: (i32, i64), by: i32) -> (i32, i64) {
    return (pair.0 + by, pair.1)
}

fn main() {
    wide: (i64, i64) = (1, 2)
    wide.1 = 9
    first := wide.0
    small := (1, true)
    second := small.1
    if second {
        wide.0 = first
    }
}";
    assert_eq!(codes(clean), Vec::<&'static str>::new());
}

#[test]
fn a_member_outside_the_tuple_is_said() {
    let source = "fn main() {
    pair := (1, 2)
    println($\"{}\", pair.5)
}";
    assert_eq!(codes(source), vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn a_tuple_that_disagrees_with_its_annotation_is_said() {
    let source = "fn main() {
    wide: (i64, i64, i64) = (1, 2)
}";
    assert_eq!(codes(source), vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn positional_access_walks_nothing_but_a_tuple() {
    let source = "fn main() {
    n := 1
    println($\"{}\", n.0)
}";
    assert_eq!(codes(source), vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn a_question_mark_unwraps_what_it_walks() {
    let clean = "fn third(lo: i32, hi: i32) -> Result<i32, string> {
    if lo < hi {
        return Ok(lo + hi)
    }
    return Err(\"no\")
}

fn outer(a: i32, b: i32) -> Result<i32, string> {
    first := third(a, b)?
    return Ok(first)
}

fn half(v: i32) -> Option<i32> {
    if v == 0 {
        return None
    }
    return Some(v)
}

fn chain(v: i32) -> Option<i32> {
    inner := half(v)?
    return Some(inner)
}

fn main() {
    one := outer(1, 2)
    two := chain(3)
}";
    assert_eq!(codes(clean), Vec::<&'static str>::new());
}

#[test]
fn a_question_mark_outside_its_function_is_said() {
    let source = "fn fails() -> Result<i32, string> {
    return Err(\"no\")
}

fn main() {
    x := fails()?
}";
    assert_eq!(codes(source), vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn a_question_mark_walks_nothing_else() {
    let source = "fn main() -> i32 {
    n := 1
    return n?
}";
    assert_eq!(codes(source), vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn one_question_hands_back_one_error_type() {
    let source = "fn text_failure() -> Result<i32, string> {
    return Err(\"no\")
}

fn number_failure() -> Result<i32, i32> {
    return text_failure()?
}

fn main() {
    one := number_failure()
}";
    assert_eq!(codes(source), vec![dux_diag::code::TYPE_MISMATCH]);
}

#[test]
fn free_gives_back_one_owner_of_any_shape() {
    assert_eq!(
        codes(
            "package main
fn main() {
    p := make(i32)
    free(p)
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    xs := makes(i32, 4)
    free(xs)
}"
        ),
        Vec::<&str>::new(),
        "the run `makes` answered with is an owner too"
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    text := \"dux\" + \"!\"
    free(text)
}"
        ),
        Vec::<&str>::new(),
        "the text a joining built is an owner too"
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    n: i32 = 5
    free(n)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH],
        "a number owns nothing to release"
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    p := make(i32)
    free(p, p)
}"
        ),
        vec![dux_diag::code::WRONG_ARITY],
        "one owner per call; the second free comes later"
    );
}

#[test]
fn allocation_wants_a_type_and_a_count() {
    assert_eq!(
        codes(
            "package main
fn main() {
    p := make(5)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH],
        "`make` allocates a type, and 5 is a value"
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    p := make(i32, 2)
}"
        ),
        vec![dux_diag::code::WRONG_ARITY],
        "`make` makes exactly one cell"
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    xs := makes(i32)
}"
        ),
        vec![dux_diag::code::WRONG_ARITY],
        "`makes` counts what it allocates"
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    xs := makes(i32, \"four\")
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH],
        "elements are counted in numbers"
    );
}

#[test]
fn a_pointer_written_through_needs_its_target() {
    assert_eq!(
        codes(
            "package main
fn main() {
    p := make(i32)
    *p = 7
    free(p)
}"
        ),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    p := make(i32)
    *p = \"text\"
    free(p)
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH],
        "an i32 cell holds no string"
    );
    assert_eq!(
        codes(
            "package main
fn main() {
    n: i32 = 5
    q := *n
}"
        ),
        vec![dux_diag::code::TYPE_MISMATCH],
        "only a pointer points somewhere to write through"
    );
}

#[test]
fn bitwise_operators_join_whole_numbers_without_a_word() {
    assert_eq!(
        codes(
            "package main
const READ: u32 = 1 << 1
const WRITE: u32 = 1 << 3
const BOTH: u32 = READ | WRITE

fn main() {
    usage := BOTH
    usage &= ~READ
    usage |= 0x10
    usage ^= WRITE
    usage <<= 1
    usage >>= 5
    wide: u64 = usage as u64
    turned := ~usage
    count: i64 = 2
    stepped := usage << count
    println($\"{} {} {} {}\", usage, wide, turned, stepped)
}"
        ),
        Vec::<&str>::new()
    );
}

#[test]
fn a_shift_keeps_the_type_of_the_value_it_steps() {
    let diagnostics = diagnose(
        "package main
fn main() {
    word: u32 = 8
    count: i64 = 2
    small: u16 = word << count
}",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0200"]);
    assert!(
        diagnostics[0].message.contains("`u32`"),
        "the step keeps the width it was given, not the count's: {}",
        diagnostics[0].message
    );
}

#[test]
fn a_bitwise_operator_refuses_a_float() {
    let diagnostics = diagnose(
        "package main
fn main() {
    half := 0.5
    whole := half | 1
    println($\"{whole}\")
}",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0201"]);
    assert_eq!(
        diagnostics[0].message, "there is no `|` on `f64` values",
        "the message names the operator and the type that has no bits"
    );
}

#[test]
fn two_bools_answer_to_be_the_same() {
    let diagnostics = diagnose(
        "package main
fn main() {
    left := true
    right := false
    same := left == right
    apart := left != right
    println(\"{same} {apart}\")
}",
    );
    assert!(
        diagnostics.is_empty(),
        "`==` and `!=` between two bools are answered: {:?} were said",
        diagnostics
    );
}

#[test]
fn two_bools_are_ordered_by_nothing() {
    let diagnostics = diagnose(
        "package main
fn main() {
    left := true
    right := false
    first := left < right
    println(\"{first}\")
}",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0201"]);
    assert_eq!(diagnostics[0].message, "there is no `<` on `bool` values");
}

#[test]
fn a_bitwise_operator_on_bool_points_at_the_condition_operators() {
    let diagnostics = diagnose(
        "package main
fn main() {
    left := true
    right := false
    both := left & right
    println($\"{both}\")
}",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0201"]);
    assert_eq!(diagnostics[0].message, "there is no `&` on `bool` values");
    assert_eq!(
        diagnostics[0].note.as_deref(),
        Some("`&&` joins two conditions"),
        "`&` is the shape a condition joiner wears by mistake"
    );
}

#[test]
fn a_shift_counts_with_a_whole_number() {
    let diagnostics = diagnose(
        "package main
fn main() {
    word: u32 = 0x10
    half := 0.5
    println($\"{word << half}\")
}",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0201"]);
    assert!(diagnostics[0]
        .message
        .contains("counts with a whole number"));
    assert!(diagnostics[0].message.contains("`f64`"));
}

#[test]
fn tilde_needs_a_whole_number_and_folds_over_a_constant() {
    assert_eq!(
        codes(
            "package main
const ALL: u8 = 0xff
const NOT: u8 = ~ALL

fn main() {
    println($\"{NOT}\")
}"
        ),
        Vec::<&str>::new()
    );
    let diagnostics = diagnose(
        "package main
fn main() {
    half := 0.5
    println($\"{~half}\")
}",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0201"]);
    assert!(diagnostics[0].message.contains("`~` needs a whole number"));
}

#[test]
fn an_untyped_shift_folds_and_the_answer_still_has_to_fit() {
    assert_eq!(
        codes(
            "package main
const BIT: u64 = 1 << 40

fn main() {
    println($\"{BIT}\")
}"
        ),
        Vec::<&str>::new()
    );
    let diagnostics = diagnose(
        "package main
const TIGHT: u8 = 1 << 12

fn main() {
    println($\"{TIGHT}\")
}",
    );
    assert!(
        !diagnostics.is_empty(),
        "an untyped shift is the mathematical one, so 4096 does not fit a `u8`"
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0204"]);
    assert!(diagnostics[0].message.contains("4096"));
}

#[test]
fn a_compound_bitwise_operator_needs_the_bits_of_a_whole_number() {
    let diagnostics = diagnose(
        "package main
fn main() {
    name := \"dux\"
    name |= \"!\"
}",
    );
    assert_eq!(codes_of(&diagnostics), vec!["E0201"]);
    assert_eq!(
        diagnostics[0].message,
        "`|=` needs whole numbers, not a `string`"
    );
}

#[test]
fn a_blank_body_is_a_nop() {
    for source in [
        "fn quiet() { }\nfn main() { quiet() }",
        "struct S { x: i32 }\nimpl S {\n    fn quiet(self) { }\n}\nfn main() { s := S { x: 1 }\n    s.quiet() }",
        "trait Loud {\n    fn shout(self) { }\n}\nfn main() { return }",
        "fn quiet() { return }\nfn main() { quiet() }",
        "extern \"C\" {\n    fn puts(s: *char) -> i32\n}\n\nfn main() { println(\"hi\") }",
    ] {
        assert_eq!(
            codes(source),
            Vec::<&'static str>::new(),
            "{source} says nothing to do, which is a thing a body may say"
        );
    }
}

#[test]
fn a_trait_method_written_with_a_blank_body_is_the_default_it_says() {
    let diagnostics = codes(
        "trait Loud {\n    fn shout(self) { }\n    fn name(self) -> string\n}\n\
         struct Bell { }\nimpl Loud for Bell {\n    fn name(self) -> string {\n        return \"bell\"\n    }\n}\n\
         fn main() { b := Bell { }\n    b.shout()\n    println($\"{b.name()}\") }",
    );
    assert_eq!(diagnostics, Vec::<&'static str>::new(), "{diagnostics:?}");
}

#[test]
fn a_fn_slot_is_a_type_a_function_must_answer() {
    let fits = "package main\n\
                fn twice(n: i64) -> i64 {\n    return n + n\n}\n\
                fn take(f: fn(i64) -> i64) -> i64 {\n    return f(2)\n}\n\
                fn main() { println($\"{}\", take(&twice)) }";
    assert_eq!(
        codes(fits),
        Vec::<&'static str>::new(),
        "a function that answers what its slot asks for says nothing"
    );
    let off_shape = "package main\n\
                    fn shout(s: string) -> string {\n    return s\n}\n\
                    fn take(f: fn(i64) -> i64) -> i64 {\n    return f(2)\n}\n\
                    fn main() { println($\"{}\", take(&shout)) }";
    assert_eq!(
        codes(off_shape),
        vec!["E0201"],
        "a `fn(string) -> string` does not fit a `fn(i64) -> i64`"
    );
}

#[test]
fn calling_through_a_fn_value_checks_the_arguments_it_is_given() {
    let calls = "package main\n\
                 fn twice(n: i64) -> i64 {\n    return n + n\n}\n\
                 fn main() {\n    f := &twice\n    println($\"{}\", f(3))\n}";
    assert_eq!(
        codes(calls),
        Vec::<&'static str>::new(),
        "a `fn` value called with what it takes answers its result"
    );
    let too_many = "package main\n\
                    fn twice(n: i64) -> i64 {\n    return n + n\n}\n\
                    fn main() {\n    f := &twice\n    println($\"{}\", f(3, 4))\n}";
    assert_eq!(codes(too_many), vec!["E0112"], "the value takes one");
    let wrong_kind = "package main\n\
                      fn twice(n: i64) -> i64 {\n    return n + n\n}\n\
                      fn main() {\n    f := &twice\n    println($\"{}\", f(\"three\"))\n}";
    assert_eq!(
        codes(wrong_kind),
        vec!["E0201"],
        "a `string` is not what the value takes"
    );
    let wrong_answer = "package main\n\
                        fn twice(n: i64) -> i64 {\n    return n + n\n}\n\
                        fn main() {\n    f := &twice\n    word: string = f(3)\n}";
    assert_eq!(
        codes(wrong_answer),
        vec!["E0201"],
        "the value answers `i64`, which a `string` place will not hold"
    );
}
