use dux_cinterop::{spell, spell_report, CDecl, CType, Import as CImport};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn mini() -> Vec<CDecl> {
    seen().decls
}

fn seen() -> dux_cinterop::Seen {
    dux_cinterop::import(&CImport {
        header: "mini.h".to_string(),
        flags: Vec::new(),
        include_paths: vec![FIXTURES.to_string()],
    })
    .expect("the fixture parses")
}

fn function<'a>(decls: &'a [CDecl], named: &str) -> &'a dux_cinterop::CFunction {
    decls
        .iter()
        .find_map(|decl| match decl {
            CDecl::Function(f) if f.name == named => Some(f),
            _ => None,
        })
        .unwrap_or_else(|| panic!("`{named}` should be imported"))
}

#[test]
fn functions_arrive_with_their_shapes() {
    let decls = mini();
    let add = function(&decls, "dux_add");
    assert_eq!(
        add.params,
        vec![("a".to_string(), CType::Int), ("b".to_string(), CType::Int)]
    );
    assert_eq!(add.returns, Some(CType::Int));
    assert!(!add.variadic);

    let sum = function(&decls, "dux_sum");
    assert!(sum.variadic, "`...` is part of the shape");
    assert_eq!(sum.returns, Some(CType::Double));

    let twice = function(&decls, "dux_twice");
    assert!(
        twice.header_definition,
        "`static inline` says where the definition lives"
    );
}

#[test]
fn layout_is_read_never_rederived() {
    let decls = mini();
    let point = decls
        .iter()
        .find_map(|decl| match decl {
            CDecl::Struct(s) if s.name == "point" => Some(s),
            _ => None,
        })
        .expect("`point` is imported");
    assert_eq!(point.size, Some(8));
    assert_eq!(point.align, Some(4));
    let offsets: Vec<(&str, Option<u64>)> = point
        .fields
        .iter()
        .map(|field| (field.name.as_str(), field.offset))
        .collect();
    assert_eq!(offsets, vec![("x", Some(0)), ("y", Some(4))]);

    let rect = decls
        .iter()
        .find_map(|decl| match decl {
            CDecl::Struct(s) if s.name == "rect" => Some(s),
            _ => None,
        })
        .expect("`rect` is imported");
    assert_eq!(rect.size, Some(16));
    assert_eq!(rect.fields[0].ty, CType::Struct("point".to_string()));
}

#[test]
fn the_opaque_struct_stays_behind_a_pointer() {
    let decls = mini();
    let hidden = decls
        .iter()
        .find_map(|decl| match decl {
            CDecl::Struct(s) if s.name == "hidden" => Some(s),
            _ => None,
        })
        .expect("the forward declaration is seen");
    assert_eq!(hidden.size, None, "clang cannot size it, so nobody can");
    let hide = function(&decls, "dux_hide");
    assert!(matches!(
        &hide.params[0].1,
        CType::Pointer(target) if matches!(**target, CType::Typedef(_, _))
    ));
}

#[test]
fn enums_carry_their_integer_type_and_values() {
    let decls = mini();
    let color = decls
        .iter()
        .find_map(|decl| match decl {
            CDecl::Enum(e) if e.name == "color" => Some(e),
            _ => None,
        })
        .expect("`color` is imported");
    // clang picks the first of `int`/`unsigned` that holds every value;
    // this enum has none negative, so the C truth is `unsigned`.
    assert_eq!(color.int, CType::UInt);
    let values: Vec<(&str, i64)> = color
        .constants
        .iter()
        .map(|(name, value, _)| (name.as_str(), *value))
        .collect();
    assert_eq!(values, vec![("RED", 0), ("GREEN", 7), ("BLUE", 8)]);
}

#[test]
fn the_mapping_table_crosses_what_it_promises() {
    let text = spell("mini", &mini());
    assert!(
        text.contains("fn dux_add(a: c_int, b: c_int) -> c_int"),
        "{text}"
    );
    assert!(
        text.contains("fn dux_name() -> Option<*c_char>"),
        "a C `char *` arrives as maybe-nothing:\n{text}"
    );
    assert!(
        text.contains("fn dux_sum(count: c_int, ) -> c_double")
            || text.contains("fn dux_sum(count: c_int,) -> c_double")
            || text.contains("fn dux_sum(count: c_int) -> c_double")
            || text.contains("dux_sum(count: c_int, ...)")
            || text.contains("fn dux_sum(count: c_int, "),
        "the written list is what Dux declares:\n{text}"
    );
    assert!(text.contains("const DUX_MAX: i32 = 64"), "{text}");
    assert!(text.contains("const DUX_PAGES: i32 = 4096"), "{text}");
    assert!(text.contains("const DUX_TAG: string = \"dux\""), "{text}");
    assert!(text.contains("const DUX_RATIO: f64 = 1.5"), "{text}");
    assert!(
        text.contains("fn DUX_DOUBLED<T>(__p0: T) -> T"),
        "a function-like macro crosses as a generic function:\n{text}"
    );
    assert!(
        text.contains("return (__p0 * 2);"),
        "the body is the macro's own arithmetic, in Dux:\n{text}"
    );
    assert!(text.contains("type time_like = c_long"), "{text}");
    assert!(text.contains("struct point {"), "{text}");
    assert!(
        text.contains("#[align(4)] struct bits {\n    __dux_bytes: [u8, 4],\n}"),
        "a record with a bitfield crosses by name and holds its C size:\n{text}"
    );
    assert!(
        text.contains("struct score {"),
        "a union arrives as storage of the exact C shape:\n{text}"
    );
    assert!(
        text.contains("__dux_bytes: [c_ulong_long, 1],"),
        "the storage is the union's own 8 bytes at alignment 8:\n{text}"
    );
    assert!(
        text.contains("fn as_whole(self: *score) -> *c_int"),
        "every member is reachable through the storage:\n{text}"
    );
    assert!(
        text.contains("fn as_part(self: *score) -> *c_double"),
        "and the widest member gets the same treatment:\n{text}"
    );
    assert!(
        text.contains("struct hidden {}"),
        "an opaque record gets the empty body it deserves:\n{text}"
    );
    assert!(
        text.contains("type hidden_t = hidden"),
        "the typedef names a record that now exists:\n{text}"
    );
    assert!(
        text.contains("#[c_name(\"dux_counter\")] global dux_counter: c_int"),
        "an extern variable crosses as a window on the C storage:\n{text}"
    );
}

#[test]
fn a_macro_of_bits_crosses_as_an_expression_of_bits() {
    let text = spell("mini", &mini());
    assert!(
        text.contains("fn DUX_FLAG<T>(__p0: T) -> T"),
        "a macro that steps crosses as a generic function:\n{text}"
    );
    assert!(
        text.contains("((__p0 & 255) | (__p1 << 8))"),
        "the meet, the join and the step keep C's order:\n{text}"
    );
    assert!(text.contains("(~__p0)"), "`~` crosses as itself:\n{text}");
    assert!(
        text.contains("const DUX_LOW: i32 = 255"),
        "a hex literal keeps its own value:\n{text}"
    );
    assert!(
        text.contains("const DUX_HIGH: i32 = 255"),
        "a `u` suffix is no digit of the number:\n{text}"
    );
    assert!(
        text.contains("const DUX_STEPS: i32 = 16"),
        "an object-like macro that steps folds to its number:\n{text}"
    );
    assert!(
        text.contains("const DUX_BOTH: i32 = 19"),
        "a folded join keeps C's order:\n{text}"
    );
    assert!(
        text.contains("const DUX_TURNED: i32 = -1"),
        "`~` folds over the bits:\n{text}"
    );
    assert!(
        text.contains("const DUX_V: i32 = 773"),
        "a macro spelled through a function-like macro and other macros folds to one number:\n{text}"
    );
    assert!(
        text.contains("const DUX_VPLUS: i32 = 776"),
        "a folded name inside an expression is that expression's number:\n{text}"
    );
    assert!(
        text.contains("struct unseen {}") && text.contains("type unseen_t = Option<*unseen>"),
        "a handle the header names but never declares crosses as a name and a pointer:\n{text}"
    );
    assert!(
        text.contains("type valve = rawptr"),
        "a handle minted by a macro, with its record tag never spelled out, crosses as `rawptr`:\n{text}"
    );
}

#[test]
fn long_double_crosses_as_c_long_double() {
    let decls = mini();
    let wide = function(&decls, "dux_wide");
    assert!(
        matches!(wide.returns, Some(CType::LongDouble)),
        "clang says `long double` and the walk keeps it"
    );
    let text = spell("mini", &decls);
    assert!(
        text.contains(
            "fn dux_wide(x: c_long_double, spare: Option<*c_long_double>) -> c_long_double"
        ),
        "C's widest float arrives whole, never disguised as a double:\n{text}"
    );
}

#[test]
fn static_inline_reaches_the_module_through_a_wrapper() {
    let decls = mini();
    let text = spell("mini", &decls);
    assert!(
        text.contains("#[c_name(\"__duxw_mini_dux_twice\")] fn dux_twice(x: c_int) -> c_int"),
        "the declaration binds to the doorway, not the private name:\n{text}"
    );
    let source = dux_cinterop::c_source("mini", &["mini.h".to_string()], &[], &decls);
    assert!(
        source.contains("int __duxw_mini_dux_twice(int __p0) { return (dux_twice)(__p0); }"),
        "the wrapper is what clang compiles:\n{source}"
    );
    let with_defines = dux_cinterop::c_source(
        "mini",
        &["mini.h".to_string()],
        &[("MINI_ON".to_string(), "1".to_string())],
        &decls,
    );
    assert!(
        with_defines.starts_with("#define MINI_ON 1\n#include \"mini.h\"\n"),
        "a define lands above the include, where a header can read it:\n{with_defines}"
    );
    assert!(
        !source.contains("__duxw_mini_dux_add"),
        "a function with a library behind it needs no doorway:\n{source}"
    );
}

#[test]
fn a_union_member_of_a_record_crosses_with_it() {
    let decls = mini();
    let text = spell("mini", &decls);
    assert!(
        text.contains("struct pixel {"),
        "the member union is spelled before anyone holds it:\n{text}"
    );
    assert!(
        text.contains("__dux_bytes: [c_uint, 4],"),
        "a 16-byte union of 4-byte alignment is four `c_uint`s:\n{text}"
    );
    assert!(
        text.contains("fn as_rgba(self: *pixel) -> *[c_uint, 4]"),
        "an array member is reached through a pointer to the array:\n{text}"
    );
    assert!(
        text.contains("fn as_channels(self: *pixel) -> *[c_float, 4]"),
        "{text}"
    );
    assert!(
        text.contains("first: pixel,"),
        "the record holds the union by value, as C does:\n{text}"
    );
    assert!(
        text.contains("type pixel_t = pixel"),
        "the typedef names the union record:\n{text}"
    );
    assert!(
        text.contains("#[c_name(\"__duxw_mini_pixel_red\")] fn pixel_red(p: pixel) -> c_uint"),
        "a union by value travels through a wrapper, like any record:\n{text}"
    );
    let source = dux_cinterop::c_source("mini", &["mini.h".to_string()], &[], &decls);
    assert!(
        source.contains("union pixel *__p0"),
        "the doorway opens the union with C's own spelling:\n{source}"
    );
}

#[test]
fn an_anonymous_member_of_a_union_keeps_the_layout_and_loses_its_name() {
    let text = spell("mini", &mini());
    assert!(
        text.contains("struct counter {"),
        "the named union crosses even with an anonymous member:\n{text}"
    );
    assert!(
        text.contains("fn as_whole(self: *counter) -> *c_long"),
        "the member clang gave a name gets an accessor:\n{text}"
    );
}

#[test]
fn a_function_pointer_typedef_arrives_as_a_fn_type() {
    let text = spell("mini", &mini());
    assert!(
        text.contains("type dux_cb = fn(c_int) -> c_int"),
        "a `PFN_*` of the header arrives as a Dux `fn` type:\n{text}"
    );
    assert!(
        text.contains("fn dux_call_it(f: dux_cb, x: c_int) -> c_int"),
        "a signature taking the typedef crosses on the typedef's name:\n{text}"
    );
    assert!(
        text.contains("announce: dux_cb,"),
        "a record may hold a callback, as the debug messenger does:\n{text}"
    );
}

#[test]
fn a_real_header_walks() {
    let decls = dux_cinterop::import(&CImport {
        header: "time.h".to_string(),
        flags: Vec::new(),
        include_paths: Vec::new(),
    })
    .expect("`time.h` parses")
    .decls;
    let time = function(&decls, "time");
    assert!(matches!(&time.params[0].1, CType::Pointer(_)));
    let spelled = spell("mini", &decls);
    assert!(
        spelled.contains("fn time("),
        "the declaration reads as Dux:\n{spelled}"
    );
    assert!(
        spelled.contains("type time_t = c_long"),
        "a typedef of `long` crosses as `c_long`, not `i64`:\n{spelled}"
    );
}

#[test]
fn stdio_is_variadic_and_size_t_means_usize() {
    let decls = dux_cinterop::import(&CImport {
        header: "stdio.h".to_string(),
        flags: Vec::new(),
        include_paths: Vec::new(),
    })
    .expect("`stdio.h` parses")
    .decls;
    let printf = function(&decls, "printf");
    assert!(printf.variadic);
    let spelled = spell("mini", &decls);
    assert!(spelled.contains("fn printf("), "{spelled}");
    assert!(
        !spelled.contains("type size_t"),
        "`size_t` means `usize`; there is nothing left to say:\n{spelled}"
    );
    assert!(
        spelled.contains("struct _IO_FILE {"),
        "FILE crosses by name, the promise an opaque record makes:\n{spelled}"
    );
    assert!(
        !spelled.contains("_flags"),
        "FILE's fields stay on the C side:\n{spelled}"
    );
}

#[test]
fn nothing_that_did_not_cross_is_quietly_waiting() {
    let mut missed = seen().skipped;
    missed.extend(spell_report("mini", &mini()).1);
    let named = |needle: &str| -> bool { missed.iter().any(|skip| skip.name == needle) };
    assert!(
        !named("score"),
        "the union crossed, so it is no one's loss: {missed:?}"
    );
    assert!(
        !named("pixel"),
        "an array member is as nameable as a scalar one: {missed:?}"
    );
    assert!(
        !named("dux_counter"),
        "the extern variable crossed, so it is no one's loss: {missed:?}"
    );
}

fn hostile(header: &str, flags: Vec<String>) -> (Vec<CDecl>, Vec<dux_cinterop::Skipped>) {
    let seen = dux_cinterop::import(&CImport {
        header: header.to_string(),
        flags,
        include_paths: Vec::new(),
    })
    .unwrap_or_else(|failure| panic!("`{header}` must parse: {failure:?}"));
    let (spelled, mut missed, crossed) = spell_report("mini", &seen.decls);
    assert!(
        !crossed.is_empty(),
        "`{header}` must bring something across"
    );
    assert!(
        !spelled.contains("long double"),
        "`long double` never sneaks through pretending to be `c_double`:\n{spelled}"
    );
    missed.extend(seen.skipped);
    (seen.decls, missed)
}

#[test]
fn the_hostile_headers_cross_what_they_can_and_say_what_they_cannot() {
    for header in ["pthread.h", "time.h", "sqlite3.h", "SDL2/SDL.h", "GL/gl.h"] {
        let (decls, missed) = hostile(header, Vec::new());
        assert!(
            !decls.is_empty(),
            "`{header}` yielded no declarations at all"
        );
        for skip in &missed {
            assert!(!skip.name.is_empty(), "`{header}` skipped an unnamed name");
            assert!(
                !skip.reason.is_empty(),
                "`{}` was skipped without a reason",
                skip.name
            );
        }
    }
}

#[test]
fn a_typedef_over_an_enum_aliases_the_enum_integer() {
    let text = spell("mini", &mini());
    assert!(
        text.contains("type status = c_int"),
        "a named enum's typedef names the integer the enum sits in:\n{text}"
    );
    assert!(
        text.contains("const ST_FAIL: c_int = -3"),
        "the enum's values cross under the enum's integer:\n{text}"
    );
    assert!(
        text.contains("fn dux_code(s: status) -> c_int"),
        "a parameter spelled with the typedef keeps the typedef's name:\n{text}"
    );
}

fn record<'a>(decls: &'a [CDecl], named: &str) -> &'a dux_cinterop::CStruct {
    decls
        .iter()
        .find_map(|decl| match decl {
            CDecl::Struct(s) if s.name == named => Some(s),
            _ => None,
        })
        .unwrap_or_else(|| panic!("`{named}` should be imported"))
}

#[test]
fn a_tag_named_before_its_body_keeps_its_body() {
    let decls = mini();
    let chain = record(&decls, "chain");
    assert!(chain.defined, "the typedef's forward name is not the body");
    let fields: Vec<&str> = chain.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(fields, vec!["next", "siblings", "depth"]);

    let cargo = record(&decls, "cargo");
    assert!(cargo.defined, "a tag used before it is defined still has a body");
    assert_eq!(cargo.fields.len(), 2, "clang read the lower-down body");
}

#[test]
fn a_self_referential_record_is_written_as_one() {
    let text = spell("mini", &mini());
    assert!(
        text.contains("next: Option<*chain>,") && text.contains("siblings: Option<*Option<*chain>>,"),
        "a record that points at itself keeps both pointers:\n{text}"
    );
    assert!(
        !text.contains("type chain = chain"),
        "the tag's own typedef does not shadow the record:\n{text}"
    );
    assert!(
        text.contains("load: Option<*cargo>,"),
        "a pointer to a record defined lower down is still a pointer:\n{text}"
    );
}
