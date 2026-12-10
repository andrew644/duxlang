use dux_codegen::{CompiledModule, Options};
use dux_source::SourceMap;

fn build(source: &str) -> Result<CompiledModule, Vec<dux_diag::Diagnostic>> {
    let mut sources = SourceMap::new();
    let file = sources.add("t.dux", source.to_string());
    let lexed = dux_lexer::lex(&sources, file);
    let parsed = dux_parser::parse(&sources, &lexed.tokens);
    assert!(
        parsed.diagnostics.is_empty(),
        "the fixture should parse: {:?}",
        parsed.diagnostics
    );
    CompiledModule::build_with_line_tables(&parsed.program, Options::default(), &sources)
}

fn ir(source: &str) -> String {
    build(source).expect("builds").ir_text()
}

const SHOW: &str = r#"package main
trait Show {
    fn show(self) -> i32
}
struct Vec3 {
    x: f32,
}
impl Show for Vec3 {
    fn show(self) -> i32 {
        return 1
    }
}
"#;

#[test]
fn a_method_brought_by_a_trait_is_named_for_the_trait() {
    let ir = ir(&format!(
        "{SHOW}{}",
        r#"
fn main() {
    v := Vec3 { x: 1.0 }
    println($"{}", v.show())
}
"#
    ));
    assert!(
        ir.contains("define i32 @dux.Vec3.Show.show"),
        "the trait's method reaches the module:\n{ir}"
    );
    assert!(
        !ir.contains("@dux.Vec3.show("),
        "one function carries the method, not two:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @dux.Vec3.Show.show("),
        "the dot-call reaches it under that name:\n{ir}"
    );
}

#[test]
fn a_default_the_impl_left_out_is_still_emitted() {
    let ir = ir(
        r#"package main
trait Show {
    fn show(self) -> i32
    fn twice(self) -> i32 {
        return 2
    }
}
struct Vec3 {
    x: f32,
}
impl Show for Vec3 {
    fn show(self) -> i32 {
        return 1
    }
}
fn main() {
    v := Vec3 { x: 1.0 }
    println($"{}", v.twice())
}
"#,
    );
    assert!(
        ir.contains("@dux.Vec3.Show.twice"),
        "the trait wrote a body, so the impl has one:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @dux.Vec3.Show.twice"),
        "and a call reaches it:\n{ir}"
    );
}

#[test]
fn a_primitive_owns_the_methods_its_impl_wrote() {
    let ir = ir(
        r#"package main
trait Ord {
    fn less(self, other: Self) -> bool
}
impl Ord for i32 {
    fn less(self, other: i32) -> bool {
        return false
    }
}
fn main() {
    a := 1
    b := 2
    println($"{}", a.less(b))
}
"#,
    );
    assert!(
        ir.contains("@dux.i32.Ord.less"),
        "`impl Ord for i32` is an `impl` of a primitive:\n{ir}"
    );
    assert!(
        ir.contains("call i1 @dux.i32.Ord.less("),
        "and `a.less(b)` reaches it:\n{ir}"
    );
}

#[test]
fn a_generic_impl_of_a_trait_is_emitted_once_per_receiver() {
    let ir = ir(
        r#"package main
trait Ord {
    fn less(self, other: Self) -> bool
}
struct Pair<T> {
    first: T,
}
impl<T> Ord for Pair<T> {
    fn less(self, other: Pair<T>) -> bool {
        return false
    }
}
fn main() {
    a := Pair<i32> { first: 1 }
    b := Pair<i32> { first: 2 }
    println($"{}", a.less(b))
    c := Pair<bool> { first: true }
    d := Pair<bool> { first: false }
    println($"{}", c.less(d))
}
"#,
    );
    assert!(
        ir.contains("@dux.Pair.i32.Ord.less"),
        "one function per receiver the program asked for:\n{ir}"
    );
    assert!(
        ir.contains("@dux.Pair.bool.Ord.less"),
        "the same impl read at another type is another function:\n{ir}"
    );
    assert!(
        !ir.contains("@dux.Pair.Ord.less"),
        "a generic `impl` says nothing until a receiver says its types:\n{ir}"
    );
}

#[test]
fn a_call_that_spells_the_trait_out_reaches_the_same_method() {
    let ir = ir(&format!(
        "{SHOW}{}",
        r#"
fn main() {
    v := Vec3 { x: 1.0 }
    println($"{}", Show.show(v))
}
"#
    ));
    assert!(
        ir.contains("call i32 @dux.Vec3.Show.show("),
        "the trait names which method, the argument says of what:\n{ir}"
    );
}

#[test]
fn the_types_own_impl_answers_before_a_trait() {
    let ir = ir(&format!(
        "{SHOW}{}",
        r#"
impl Vec3 {
    fn show(self) -> i32 {
        return 2
    }
}
fn main() {
    v := Vec3 { x: 1.0 }
    println($"{}", v.show())
}
"#
    ));
    assert!(
        ir.contains("call i32 @dux.Vec3.show("),
        "what the type owns wins the plain name, as the checker says it should:\n{ir}"
    );
    assert!(
        !ir.contains("call i32 @dux.Vec3.Show.show("),
        "and the trait's is left alone:\n{ir}"
    );
}

#[test]
fn self_means_the_type_the_impl_was_written_on() {
    let ir = ir(
        r#"package main
trait Pack {
    fn twice(self) -> Self
}
struct Vec3 {
    x: f32,
}
impl Pack for Vec3 {
    fn twice(self) -> Self {
        return self
    }
}
fn main() {
    v := Vec3 { x: 1.0 }
    w := v.twice()
    println($"{}", w.x)
}
"#,
    );
    assert!(
        ir.contains("@dux.Vec3.Pack.twice"),
        "`Self` as a return type is the record itself:\n{ir}"
    );
}

#[test]
fn a_sum_type_is_an_owner_too() {
    let ir = ir(
        r#"package main
trait Show {
    fn named(self) -> i32
}
enum Shape {
    Circle(f32),
    Square(f32),
}
impl Show for Shape {
    fn named(self) -> i32 {
        return 1
    }
}
fn main() {
    s := Shape::Circle(1.0)
    println($"{}", s.named())
}
"#,
    );
    assert!(
        ir.contains("@dux.Shape.Show.named"),
        "a sum type stands behind a trait:\n{ir}"
    );
}
