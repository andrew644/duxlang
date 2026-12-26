//! The mapping table (DESIGN 5.2), written once: `CDecl` in, Dux source
//! text out. The driver feeds this text through the same parse-check-emit
//! road as any other module body, so the importer's output is exactly the
//! declarations a program could have written by hand — because they are.

use crate::{
    wrapper_name, CDecl, CEnum, CFunction, CStruct, CType, CTypedef, CVariable, MacroValue,
};

/// Spell a namespace's worth of C declarations as Dux. A declaration the
/// table cannot cross today is left out, silently for now and loudly for
/// `dux cimports` later; nothing half-mapped sneaks through.
pub fn spell(namespace: &str, decls: &[CDecl]) -> String {
    spell_report(namespace, decls).0
}

/// Spell the namespace and name everything that did not cross. The names
/// here are the whole point of `dux cimports`: a header is a negotiation,
/// and the program deserves to know what it lost.
pub fn spell_report(
    namespace: &str,
    decls: &[CDecl],
) -> (String, Vec<crate::Skipped>, Vec<String>) {
    let mut missed: Vec<crate::Skipped> = Vec::new();
    let mut crossed: Vec<String> = Vec::new();
    let text = spell_with(namespace, decls, &mut missed, &mut crossed);
    (text, missed, crossed)
}

fn spell_with(
    namespace: &str,
    decls: &[CDecl],
    missed: &mut Vec<crate::Skipped>,
    crossed: &mut Vec<String>,
) -> String {
    let mut out = String::new();
    let mut externals: Vec<&CFunction> = Vec::new();
    let mut types: Vec<(String, String)> = Vec::new();
    let mut globals: Vec<(String, String)> = Vec::new();
    let mut constants: Vec<(String, String)> = Vec::new();
    let mut emitted: std::collections::HashSet<String> = std::collections::HashSet::new();
    // A macro that shares a C function's name is that function's alias in
    // the header's own source; the function's real signature wins, and the
    // macro says so rather than spelling a second function of one name.
    let declared_functions: std::collections::HashSet<&str> = decls
        .iter()
        .filter_map(|decl| match decl {
            CDecl::Function(function) => Some(function.name.as_str()),
            _ => None,
        })
        .collect();
    let ctx = Ctx::new(decls);
    for decl in decls {
        match decl {
            CDecl::Function(function) => {
                // C keeps functions in a namespace of their own, so `struct
                // stat` and `stat` coexist there. Dux has one name space, and
                // the record is what other declarations point at: the
                // function steps aside and says so.
                if emitted.contains(&function.name) {
                    missed.push(crate::Skipped {
                        name: function.name.clone(),
                        reason: "a name of this shape already crossed as a type".to_string(),
                    });
                    continue;
                }
                externals.push(function);
                emitted.insert(function.name.clone());
            }
            CDecl::Struct(record) if record.union => {
                let nameable =
                    is_plain_name(&record.name) || anon_named(&record.name).is_some();
                if let Some(text) = union_body(&ctx, record) {
                    if nameable {
                        keep_record(
                            &mut emitted,
                            &mut types,
                            missed,
                            shown(&ctx, &record.name),
                            text,
                        );
                    }
                    continue;
                }
                if !nameable {
                    missed.push(crate::Skipped {
                        name: record.name.clone(),
                        reason: "anonymous records stay unnamed".to_string(),
                    });
                    continue;
                }
                // The name still crosses, empty as `FILE` is: pointers to a
                // union the table cannot size still travel, and a record
                // that holds one by value is opaque for the same reason.
                keep(
                    &mut emitted,
                    &mut types,
                    shown(&ctx, &record.name),
                    opaque_body(&record.name, record),
                );
                missed.push(crate::Skipped {
                    name: record.name.clone(),
                    reason: if record.size.is_none() {
                        "the union is a forward declaration: nobody can size it".to_string()
                    } else {
                        "union body stays behind: a member does not cross".to_string()
                    },
                });
            }
            CDecl::Struct(record) => {
                if ctx.opaque.contains(&record.name) {
                    missed.push(crate::Skipped {
                        name: record.name.clone(),
                        reason: "record body stays behind: a field does not cross".to_string(),
                    });
                }
                if let Some(text) = spell_struct(&ctx, record) {
                    keep_record(
                        &mut emitted,
                        &mut types,
                        missed,
                        shown(&ctx, &record.name),
                        text,
                    );
                } else if !ctx.opaque.contains(&record.name) {
                    missed.push(crate::Skipped {
                        name: record.name.clone(),
                        reason: if is_plain_name(&record.name) {
                            "a field cannot be spelled".to_string()
                        } else {
                            "anonymous records stay unnamed".to_string()
                        },
                    });
                }
            }
            CDecl::Typedef(definition) => {
                if let Some(text) = spell_typedef(&ctx, definition) {
                    keep(&mut emitted, &mut types, safe(&definition.name), text);
                } else if !is_exact_width(&definition.name) {
                    missed.push(crate::Skipped {
                        name: definition.name.clone(),
                        reason: "the typedef's target has no Dux shape".to_string(),
                    });
                }
            }
            CDecl::Enum(enumeration) => {
                for (name, value, _) in &enumeration.constants {
                    let int =
                        spelling(&ctx, &enumeration.int).unwrap_or_else(|| "c_int".to_string());
                    let named = safe(name);
                    keep(
                        &mut emitted,
                        &mut constants,
                        named.clone(),
                        format!("const {named}: {int} = {value}"),
                    );
                }
            }
            CDecl::Variable(global) => {
                if let Some(text) = constant_spelling(&ctx, global) {
                    keep(&mut emitted, &mut constants, global.name.clone(), text);
                } else if global.file_local {
                    missed.push(crate::Skipped {
                        name: global.name.clone(),
                        reason: "the variable belongs to one translation unit".to_string(),
                    });
                } else if !is_plain_name(&global.name) {
                    missed.push(crate::Skipped {
                        name: global.name.clone(),
                        reason: "the name is not one Dux can write".to_string(),
                    });
                } else {
                    match variable_spelling(&ctx, &global.ty) {
                        Ok(text) => {
                            let named = safe(&global.name);
                            keep(
                                &mut emitted,
                                &mut globals,
                                global.name.clone(),
                                format!("#[c_name(\"{}\")] global {named}: {text}", global.name),
                            );
                        }
                        Err(reason) => missed.push(crate::Skipped {
                            name: global.name.clone(),
                            reason: reason.to_string(),
                        }),
                    }
                }
            }
            CDecl::Macro(macro_value) => {
                if matches!(&macro_value.value, MacroValue::Function { .. })
                    && declared_functions.contains(macro_value.name.as_str())
                {
                    missed.push(crate::Skipped {
                        name: macro_value.name.clone(),
                        reason: "a C function of this name outranks the macro".to_string(),
                    });
                    continue;
                }
                match spell_macro(macro_value) {
                    Some(text) => {
                        keep(&mut emitted, &mut constants, macro_value.name.clone(), text);
                    }
                    None => missed.push(crate::Skipped {
                        name: macro_value.name.clone(),
                        reason: match &macro_value.value {
                            MacroValue::Function { params, .. } => {
                                if params.is_empty() {
                                    "a macro function with no parameters has no type to infer"
                                        .to_string()
                                } else {
                                    "the macro body is more than an expression over its parameters"
                                        .to_string()
                                }
                            }
                            _ => "the macro does not fold to a constant".to_string(),
                        },
                    }),
                }
            }
        }
    }
    for (name, text) in types {
        crossed.push(name);
        out.push_str(&publish(&text));
        out.push('\n');
    }
    for (name, text) in globals {
        crossed.push(name);
        out.push_str(&publish(&text));
        out.push('\n');
    }
    if !externals.is_empty() {
        out.push_str("extern \"C\" {\n");
        for function in externals {
            let Some(text) = spell_function(&ctx, function) else {
                missed.push(crate::Skipped {
                    name: function.name.clone(),
                    reason: "the signature has no Dux spelling".to_string(),
                });
                continue;
            };
            // A `static inline` definition is called through the wrapper
            // the compiled translation unit hands it: the symbol a Dux
            // declaration binds to is the doorway, not the private name.
            // Two reasons to call through a wrapper: a `static inline`
            // definition needs a doorway out of the translation unit, and
            // a record crossing the boundary by value needs the one
            // spelling everybody agrees on — result through a slot,
            // records in through pointers.
            let needs_wrapper = function.header_definition || crate::wraps_record(function);
            let text = if needs_wrapper {
                match wrapper_name(namespace, function) {
                    Some(wrapper) => format!("#[c_name(\"{wrapper}\")] {text}"),
                    None => {
                        missed.push(crate::Skipped {
                            name: function.name.clone(),
                            reason: if function.variadic {
                                "a variadic function cannot be wrapped".to_string()
                            } else {
                                "a wrapper for this signature cannot be written in C".to_string()
                            },
                        });
                        continue;
                    }
                }
            } else {
                text
            };
            crossed.push(function.name.clone());
            out.push_str("    ");
            out.push_str(&text);
            out.push('\n');
        }
        out.push_str("}\n\n");
    }
    for (name, text) in constants {
        crossed.push(name);
        out.push_str(&publish(&text));
        out.push('\n');
    }
    out
}

/// A boundary module is an opening, not a hiding place: everything that
/// crosses from C is said in public, and only the first line takes the
/// marker — a spelled struct often walks into its own `impl`.
fn publish(text: &str) -> String {
    match text.split_once('\n') {
        Some((head, rest)) => format!("{head}\n{rest}"),
        None => format!("{text}"),
    }
}

/// A global crosses when Dux can name its type and hold its storage: the
/// variable is then a window on the C definition, read and written in
/// place. Arrays and function pointers have no `global` shape yet, and a
/// record with no body has no size to give the window.
/// A `static const` of integer or enum type is a constant the header wrote
/// as a variable; it crosses as a Dux `const` of the same integer the
/// enum or the word carries. Anything else — an array, a struct, a real
/// variable that merely looks const — stays a variable, and a file-local
/// one has no symbol to link.
fn constant_spelling(ctx: &Ctx, global: &CVariable) -> Option<String> {
    let value = global.constant?;
    global.file_local.then_some(())?;
    if !is_plain_name(&global.name) {
        return None;
    }
    let underlying = resolve(&global.ty);
    let integer: &CType = match underlying {
        CType::Enum(name) => ctx.enum_int(name)?,
        CType::Short
        | CType::UShort
        | CType::Int
        | CType::UInt
        | CType::Long
        | CType::ULong
        | CType::LongLong
        | CType::ULongLong => underlying,
        _ => return None,
    };
    let text = spelling(ctx, integer)?;
    let named = safe(&global.name);
    Some(format!("const {named}: {text} = {value}"))
}

fn variable_spelling(ctx: &Ctx, ty: &CType) -> Result<String, &'static str> {
    match resolve(ty) {
        CType::Array(..) => Err("a global array has no Dux shape yet"),
        CType::FuncPtr { .. } => Err("a global of function-pointer type has no Dux shape yet"),
        CType::Struct(name) | CType::Union(name) if ctx.opaque.contains(name) => {
            Err("its record type stays behind the C boundary")
        }
        _ => spelling(ctx, ty).ok_or("its type has no Dux spelling"),
    }
}

/// Record a declaration under the name it defines, once. C gives one name
/// two lives now and then — glibc spells `FP_NAN` both a macro and an enum
/// constant — and the second definition of a name is the one nobody asked
/// for twice.
fn keep(
    emitted: &mut std::collections::HashSet<String>,
    sink: &mut Vec<(String, String)>,
    named: String,
    text: String,
) -> bool {
    if emitted.insert(named.clone()) {
        sink.push((named, text));
        return true;
    }
    false
}

/// A record whose name a function already took: C gives them separate
/// namespaces, Dux does not, and the record is the one that has to say it
/// stayed behind — a field that points at it names the omission.
fn keep_record(
    emitted: &mut std::collections::HashSet<String>,
    types: &mut Vec<(String, String)>,
    missed: &mut Vec<crate::Skipped>,
    named: String,
    text: String,
) {
    if !keep(emitted, types, named.clone(), text) {
        missed.push(crate::Skipped {
            name: named,
            reason: "a function of this name crossed first: Dux keeps one".to_string(),
        });
    }
}

/// The exact-width names mean what they say, and they mean Dux types
/// (DESIGN 5.2: `int8_t`..`uint64_t` map straight through). The typedefs
/// that hold them are not imported — there is nothing left to say.
fn is_exact_width(name: &str) -> bool {
    matches!(
        name,
        "int8_t"
            | "int16_t"
            | "int32_t"
            | "int64_t"
            | "uint8_t"
            | "uint16_t"
            | "uint32_t"
            | "uint64_t"
            | "size_t"
            | "ssize_t"
            | "__size_t"
            | "__ssize_t"
            | "ptrdiff_t"
            | "intptr_t"
            | "uintptr_t"
    )
}

fn exact_width(name: &str) -> Option<&'static str> {
    Some(match name {
        "int8_t" => "i8",
        "int16_t" => "i16",
        "int32_t" => "i32",
        "int64_t" => "i64",
        "uint8_t" => "u8",
        "uint16_t" => "u16",
        "uint32_t" => "u32",
        "uint64_t" => "u64",
        "size_t" | "uintptr_t" | "__size_t" => "usize",
        "ssize_t" | "ptrdiff_t" | "intptr_t" | "__ssize_t" => "isize",
        _ => return None,
    })
}

fn spell_typedef(ctx: &Ctx, definition: &CTypedef) -> Option<String> {
    if is_exact_width(&definition.name) || !is_plain_name(&definition.name) {
        return None;
    }
    // A typedef gets a line when the name is writable and what it names can
    // cross: primitives, records the table emitted (a forward declaration
    // included, which is all `FILE` ever needs to be), and function pointers
    // — the shape every `PFN_*` hides behind a pointer-to-function. An alias
    // whose name clang guards with `__` stays transparent, so nothing dangles.
    let underlying = resolve(&definition.underlying);
    if !typedef_shape(ctx, underlying) {
        return None;
    }
    let callable = fn_typedef(underlying);
    let spelled = spelling(ctx, callable.unwrap_or(underlying))?;
    Some(format!("type {} = {spelled}", safe(&definition.name)))
}

/// Whether a typedef names something Dux can hold a name for: a primitive,
/// a record the table emitted, a function pointer — and every pointer,
/// which is the shape a Vulkan handle wears: a name for an address no Dux
/// record stands behind, crossing as `rawptr` under the handle's own name.
fn typedef_shape(ctx: &Ctx, underlying: &CType) -> bool {
    is_primitive(underlying)
        || ctx.has_record(underlying)
        || fn_typedef(underlying).is_some()
        || matches!(underlying, CType::Enum(name) if ctx.enum_int(name).is_some())
        || (matches!(underlying, CType::Pointer(_)) && spelling(ctx, underlying).is_some())
}

/// C spells a function-pointer typedef as a pointer to a function; Dux names
/// the same word by the function itself. Peeling the pointer is what lets a
/// `PFN_vk*` arrive as a callable `fn` type. A variadic signature has no Dux
/// spelling, so it is no function shape at all.
fn fn_typedef(underlying: &CType) -> Option<&CType> {
    let pointed = match resolve(underlying) {
        CType::Pointer(target) => resolve(target),
        other => other,
    };
    matches!(
        pointed,
        CType::FuncPtr {
            variadic: false,
            ..
        }
    )
    .then_some(pointed)
}

/// Walk typedef aliases to the thing they finally mean.
fn resolve(ty: &CType) -> &CType {
    match ty {
        CType::Typedef(_, underlying) => resolve(underlying),
        other => other,
    }
}

fn is_primitive(ty: &CType) -> bool {
    matches!(
        ty,
        CType::Bool
            | CType::Char
            | CType::SChar
            | CType::UChar
            | CType::Short
            | CType::UShort
            | CType::Int
            | CType::UInt
            | CType::Long
            | CType::ULong
            | CType::LongLong
            | CType::ULongLong
            | CType::Float
            | CType::Double
    )
}

/// The name Dux gives a C name that collides with one of its keywords. A
/// C struct is free to field a member called `type`; Dux has to write it
/// down as something, and a trailing underscore says which.
fn safe(name: &str) -> String {
    const RESERVED: &[&str] = &[
        "package", "import", "fn", "struct", "enum", "type", "const", "global", "impl", "union",
        "mod", "extern", "if", "else", "while", "for", "in", "loop", "break", "continue", "defer",
        "match", "return", "as", "when", "true", "false",
    ];
    if RESERVED.contains(&name) {
        format!("{name}_")
    } else {
        name.to_string()
    }
}

/// Whether a C name can be written down in Dux. clang spells an anonymous
/// nested record `struct (unnamed at ...)`, and that is not anybody's name.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        && !name.starts_with(|c: char| c.is_ascii_digit())
}

/// The name clang wrote for a record declared without one — `struct
/// (unnamed at header.h:5416:5)`. C lets these hide inside other records;
/// Dux names every record, and the position clang recorded becomes the
/// name: stable for one place in one header, unique across the namespace.
fn anon_named(raw: &str) -> Option<String> {
    let at = raw
        .strip_prefix("struct (unnamed at ")
        .or_else(|| raw.strip_prefix("union (unnamed at "))?
        .strip_suffix(')')?;
    let place: String = at
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    Some(format!("unnamed_{place}"))
}

/// The name a record is shown under: its own when it has one, the
/// position-name when it does not.
fn shown(ctx: &Ctx, raw: &str) -> String {
    ctx.anon
        .get(raw)
        .cloned()
        .unwrap_or_else(|| raw.to_string())
}

fn record_crosses(
    ctx: &Ctx,
    name: &str,
    bodies: &std::collections::HashMap<&str, &CStruct>,
    underlying: &std::collections::HashMap<&str, &CType>,
    decided: &mut std::collections::HashMap<String, bool>,
    trail: &mut Vec<String>,
) -> bool {
    if let Some(known) = decided.get(name) {
        return *known;
    }
    if trail.iter().any(|seen| seen == name) {
        return false;
    }
    trail.push(name.to_string());
    let yes = match bodies.get(name) {
        None => false,
        // A union crosses exactly when its body can be written: the storage
        // is the whole layout, so the members only have to be nameable.
        Some(record) if record.union => union_body(ctx, record).is_some(),
        Some(record) => {
            record.size.is_some()
                && record.fields.iter().all(|field| {
                    field.bits.is_none()
                        && field_crosses(ctx, &field.ty, bodies, underlying, decided, trail)
                })
        }
    };
    trail.pop();
    decided.insert(name.to_string(), yes);
    yes
}

fn field_crosses(
    ctx: &Ctx,
    ty: &CType,
    bodies: &std::collections::HashMap<&str, &CStruct>,
    underlying: &std::collections::HashMap<&str, &CType>,
    decided: &mut std::collections::HashMap<String, bool>,
    trail: &mut Vec<String>,
) -> bool {
    match ty {
        // A pointer needs no shape from what it points at. A function pointer
        // crosses when its signature can be spelled: a Dux `fn` type names
        // one, and that is the whole of what a field or a parameter needs.
        CType::FuncPtr { .. } => spelling(ctx, ty).is_some(),
        CType::Pointer(target) => {
            if matches!(resolve(target), CType::FuncPtr { .. }) {
                return spelling(ctx, target).is_some();
            }
            true
        }
        CType::Array(element, _) => field_crosses(ctx, element, bodies, underlying, decided, trail),
        CType::Struct(name) | CType::Union(name) => {
            bodies.contains_key(name.as_str())
                && record_crosses(ctx, name, bodies, underlying, decided, trail)
        }
        CType::Typedef(_, target) => field_crosses(ctx, target, bodies, underlying, decided, trail),
        CType::Opaque(_) | CType::Void => false,
        _ => true,
    }
}

/// The storage a union needs: an array of the widest primitive its
/// alignment asks for, sized to the union's own bytes. A union's size is a
/// multiple of its alignment and every alignment is a power of two, so the
/// division is exact wherever a primitive of that width exists.
fn union_storage(size: u64, align: u64) -> Option<(&'static str, u64)> {
    let (unit, width) = match align {
        1 => ("c_uchar", 1u64),
        2 => ("c_ushort", 2),
        4 => ("c_uint", 4),
        8 => ("c_ulong_long", 8),
        16 => ("c_long_double", 16),
        _ => return None,
    };
    size.is_multiple_of(width).then_some((unit, size / width))
}

/// A union as Dux writes it: one field of exact C layout, and an
/// `as_<member>` accessor per member that reinterprets the storage. The
/// layout is clang's, read from the union itself rather than rebuilt from
/// the members, so the record is the C bytes whatever they hold.
/// The body of a record the table cannot write field by field. Where
/// clang could size it, the name crosses holding those bytes: `make` of
/// the Dux side then hands out a box the C side may actually fill, and
/// only the field names are missing, not the room. A forward declaration
/// keeps the empty promise instead — nobody knows its size.
fn opaque_body(named: &str, record: &CStruct) -> String {
    match (record.defined, record.size, record.align) {
        (true, Some(size), Some(align)) => {
            let promise = if align > 1 {
                format!("#[align({align})] ")
            } else {
                String::new()
            };
            format!("{promise}struct {named} {{\n    __dux_bytes: [u8, {size}],\n}}")
        }
        _ => format!("struct {named} {{}}"),
    }
}

fn union_body(ctx: &Ctx, record: &CStruct) -> Option<String> {
    if !record.union || record.fields.is_empty() {
        return None;
    }
    if !is_plain_name(&record.name) && anon_named(&record.name).is_none() {
        return None;
    }
    let named = shown(ctx, &record.name);
    let (unit, count) = union_storage(record.size?, record.align?)?;
    let mut accessors = String::new();
    for member in &record.fields {
        if member.bits.is_some() || !is_plain_name(&member.name) {
            return None;
        }
        let ty = spelling(ctx, &member.ty)?;
        accessors.push_str(&format!(
            "\n    fn as_{}(self: *{}) -> *{ty} {{\n        __bits := self as rawptr\n        return __bits as *{ty}\n    }}\n",
            safe(&member.name),
            named
        ));
    }
    Some(format!(
        "struct {named} {{\n    __dux_bytes: [{unit}, {count}],\n}}\n\nimpl {named} {{\n{accessors}}}\n"
    ))
}

fn spell_struct(ctx: &Ctx, record: &CStruct) -> Option<String> {
    if record.union || !(is_plain_name(&record.name) || anon_named(&record.name).is_some()) {
        return None;
    }
    let named = shown(ctx, &record.name);
    // An opaque forward declaration gets an empty body. It exists only
    // behind a pointer; Dux needs the name to exist so `*FILE` can mean
    // something, and nobody may ask the body for its size. A record whose
    // fields cannot cross is given the same body for the same reason.
    if !record.defined || record.size.is_none() || ctx.opaque.contains(&record.name) {
        return Some(opaque_body(&shown(ctx, &record.name), record));
    }
    let mut body = String::new();
    let mut width = 0u64;
    for field in &record.fields {
        if field.bits.is_some() || !is_plain_name(&field.name) {
            return None;
        }
        let spelled = spelling(ctx, &field.ty)?;
        body.push_str(&format!("    {}: {spelled},\n", safe(&field.name)));
        width += 1;
    }
    if width == 0 {
        return None;
    }
    Some(format!("struct {named} {{\n{body}}}"))
}

fn spell_function(ctx: &Ctx, function: &CFunction) -> Option<String> {
    let mut params = Vec::new();
    for (at, (name, ty)) in function.params.iter().enumerate() {
        let spelled = spelling(ctx, ty)?;
        // C lets a declaration leave a parameter unnamed; Dux always names
        // them, and the name of an extern parameter is nobody's business.
        let named = if name.is_empty() {
            format!("_{at}: {spelled}")
        } else {
            format!("{}: {spelled}", safe(name))
        };
        params.push(named);
    }
    let head = format!("fn {}({})", function.name, params.join(", "));
    match &function.returns {
        None => Some(head),
        Some(ty) => Some(format!("{head} -> {}", spelling(ctx, ty)?)),
    }
}

fn spell_macro(macro_value: &crate::CMacro) -> Option<String> {
    match &macro_value.value {
        MacroValue::Int(value) => {
            // The value says how wide it is. C's biggest unsigned constants
            // (`UINTPTR_MAX` and friends) have no signed home at all, and
            // `u64` is where they fit.
            let int = if *value >= i32::MIN as i128 && *value <= i32::MAX as i128 {
                "i32"
            } else if *value >= i64::MIN as i128 && *value <= i64::MAX as i128 {
                "i64"
            } else if *value >= 0 && *value <= u64::MAX as i128 {
                "u64"
            } else {
                return None;
            };
            Some(format!(
                "const {}: {int} = {value}",
                safe(&macro_value.name)
            ))
        }
        MacroValue::Float(value) => Some(format!(
            "const {}: f64 = {}",
            safe(&macro_value.name),
            spell_float(*value)?
        )),
        MacroValue::Text(text) => Some(format!(
            "const {}: string = \"{}\"",
            safe(&macro_value.name),
            text
        )),
        MacroValue::Function { params, body } => {
            if params.is_empty() || !is_plain_name(&macro_value.name) {
                return None;
            }
            let expression = macro_expression(body, params)?;
            let written: Vec<String> = (0..params.len()).map(|at| format!("__p{at}: T")).collect();
            Some(format!(
                "fn {}<T>({}) -> T {{\n    return {expression};\n}}",
                safe(&macro_value.name),
                written.join(", ")
            ))
        }
    }
}

/// Write a function-like macro's body as a Dux expression: parameters
/// become positional generic slots, literals keep their values, and the
/// operators are the ones Dux speaks. Anything the language has no
/// spelling for - a call, a cast, `sizeof`, a name that is not a parameter -
/// is not an expression, and the macro waits.
type MacroPieces<'a> = std::iter::Peekable<std::slice::Iter<'a, &'a str>>;

fn macro_expression(body: &[String], params: &[String]) -> Option<String> {
    let pieces: Vec<&str> = body.iter().map(String::as_str).collect();
    let mut peek = pieces.iter().peekable();
    let written = macro_conditional(&mut peek, params)?;
    peek.peek().is_none().then_some(written)
}

fn macro_conditional(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    let test = macro_binary(peek, params, &["||"], macro_and)?;
    if peek.peek().copied().copied() != Some("?") {
        return Some(test);
    }
    peek.next()?;
    let arm = macro_conditional(peek, params)?;
    if peek.next().copied() != Some(":") {
        return None;
    }
    let otherwise = macro_conditional(peek, params)?;
    Some(format!("if {test} {{ {arm} }} else {{ {otherwise} }}"))
}

fn macro_and(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["&&"], macro_bit_or)
}

/// C joins bits below the comparisons and Dux joins them above them, so each
/// level is written down in C's order and every pair comes back parenthesised.
fn macro_bit_or(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["|"], macro_bit_xor)
}

fn macro_bit_xor(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["^"], macro_bit_and)
}

fn macro_bit_and(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["&"], macro_equality)
}

fn macro_equality(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["==", "!="], macro_relation)
}

fn macro_relation(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["<", "<=", ">", ">="], macro_shift)
}

fn macro_shift(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["<<", ">>"], macro_additive)
}

fn macro_additive(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["+", "-"], macro_multiplicative)
}

fn macro_multiplicative(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    macro_binary(peek, params, &["*", "/", "%"], macro_unary)
}

fn macro_binary(
    peek: &mut MacroPieces<'_>,
    params: &[String],
    operators: &[&str],
    below: fn(&mut MacroPieces<'_>, &[String]) -> Option<String>,
) -> Option<String> {
    let mut left = below(peek, params)?;
    while let Some(operator) = peek
        .peek()
        .copied()
        .copied()
        .filter(|piece| operators.contains(piece))
    {
        peek.next()?;
        let right = below(peek, params)?;
        left = format!("({left} {operator} {right})");
    }
    Some(left)
}

fn macro_unary(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    match peek.peek().copied().copied() {
        Some(operator @ ("-" | "+" | "!" | "~")) => {
            peek.next()?;
            let inner = macro_unary(peek, params)?;
            Some(format!("({operator}{inner})"))
        }
        _ => macro_atom(peek, params),
    }
}

fn macro_atom(peek: &mut MacroPieces<'_>, params: &[String]) -> Option<String> {
    let piece = peek.next()?;
    if *piece == "(" {
        let inside = macro_conditional(peek, params)?;
        if peek.next().copied() == Some(")") {
            Some(inside)
        } else {
            None
        }
    } else if let Some(at) = params.iter().position(|param| param == piece) {
        Some(format!("__p{at}"))
    } else {
        match crate::walk::literal(piece)? {
            MacroValue::Int(value) => Some(value.to_string()),
            MacroValue::Float(value) => spell_float(value),
            MacroValue::Text(_) | MacroValue::Function { .. } => None,
        }
    }
}

/// Spell a float so the lexer reads it back as one. A big value written
/// plain is all digits — `340282346600000000000000000000000000000` — and
/// digits alone are an integer the widest type cannot hold, so the plain
/// spelling gives way to an exponent with a decimal mantissa.
fn spell_float(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    let plain = format!("{value}");
    if plain.contains('.') {
        return Some(plain);
    }
    let exponential = format!("{value:e}");
    let (mantissa, exponent) = exponential.split_once('e')?;
    let mantissa = if mantissa.contains('.') {
        mantissa.to_string()
    } else {
        format!("{mantissa}.0")
    };
    Some(format!("{mantissa}e{exponent}"))
}

/// The Dux spelling of a C type, or `None` when the table has no crossing
/// for it today. Pointers arrive as `Option<*T>`: NULL means "no value" far
/// more often than it means "crash now" (DESIGN 5.2).
/// What a spelled name may lean on: the enums whose integer type it needs
/// and the records and typedefs the table actually emitted.
struct Ctx {
    enums: Vec<CEnum>,
    records: std::collections::HashSet<String>,
    unions: std::collections::HashSet<String>,
    typedefs: std::collections::HashSet<String>,
    /// Anonymous records by the name clang wrote for them, each mapped to
    /// the position-name it is shown under.
    anon: std::collections::HashMap<String, String>,
    /// Records a body cannot be written for: one of their fields holds a
    /// union, an anonymous record, or another record with the same trouble.
    /// They cross by name with an empty body, the promise `FILE` makes:
    /// pointers travel, shapes do not.
    opaque: std::collections::HashSet<String>,
}

impl Ctx {
    fn new(decls: &[CDecl]) -> Self {
        let mut ctx = Ctx {
            enums: Vec::new(),
            records: std::collections::HashSet::new(),
            unions: std::collections::HashSet::new(),
            typedefs: std::collections::HashSet::new(),
            anon: std::collections::HashMap::new(),
            opaque: std::collections::HashSet::new(),
        };
        for decl in decls {
            match decl {
                CDecl::Enum(enumeration) => ctx.enums.push(enumeration.clone()),
                CDecl::Struct(record) if !record.union && is_plain_name(&record.name) => {
                    ctx.records.insert(record.name.clone());
                }
                CDecl::Struct(record) if record.union && is_plain_name(&record.name) => {
                    ctx.unions.insert(record.name.clone());
                }
                CDecl::Struct(record) if anon_named(&record.name).is_some() => {
                    ctx.anon
                        .insert(record.name.clone(), anon_named(&record.name).unwrap());
                    if record.union {
                        ctx.unions.insert(record.name.clone());
                    } else {
                        ctx.records.insert(record.name.clone());
                    }
                }
                _ => {}
            }
        }
        for decl in decls {
            if let CDecl::Typedef(definition) = decl {
                if is_plain_name(&definition.name) && !is_exact_width(&definition.name) && {
                    typedef_shape(&ctx, resolve(&definition.underlying))
                } {
                    ctx.typedefs.insert(definition.name.clone());
                }
            }
        }
        let mut bodies = std::collections::HashMap::new();
        let mut underlying = std::collections::HashMap::new();
        for decl in decls {
            match decl {
                CDecl::Struct(record) if is_plain_name(&record.name) || ctx.anon.contains_key(&record.name) => {
                    bodies.insert(record.name.as_str(), record);
                }
                CDecl::Typedef(definition) => {
                    underlying.insert(definition.name.as_str(), &definition.underlying);
                }
                _ => {}
            }
        }
        let mut waiting = Vec::new();
        for name in ctx.records.iter() {
            let mut decided = std::collections::HashMap::new();
            let mut trail = Vec::new();
            if !record_crosses(&ctx, name, &bodies, &underlying, &mut decided, &mut trail) {
                waiting.push(name.clone());
            }
        }
        for name in waiting {
            ctx.opaque.insert(name);
        }
        ctx
    }

    fn has_record(&self, ty: &CType) -> bool {
        match ty {
            CType::Struct(name) | CType::Union(name) => {
                self.records.contains(name) || self.unions.contains(name)
            }
            _ => false,
        }
    }

    fn enum_int(&self, name: &str) -> Option<&CType> {
        self.enums
            .iter()
            .find(|enumeration| enumeration.name == name)
            .map(|enumeration| &enumeration.int)
    }
}

fn spelling(ctx: &Ctx, ty: &CType) -> Option<String> {
    let simple: &'static str = match ty {
        CType::Void => return None,
        CType::Bool => "c_bool",
        CType::Char => "c_char",
        CType::SChar => "c_schar",
        CType::UChar => "c_uchar",
        CType::Short => "c_short",
        CType::UShort => "c_ushort",
        CType::Int => "c_int",
        CType::UInt => "c_uint",
        CType::Long => "c_long",
        CType::ULong => "c_ulong",
        CType::LongLong => "c_long_long",
        CType::ULongLong => "c_ulong_long",
        CType::Float => "c_float",
        CType::Double => "c_double",
        // C's widest float keeps a type of its own (DESIGN 5.2): there is no
        // IEEE shape for it to borrow, and pretending it is a `c_double`
        // would mislay both its size and its ABI.
        CType::LongDouble => "c_long_double",
        CType::Pointer(target) => {
            if matches!(resolve(target), CType::Void) {
                return Some("rawptr".to_string());
            }
            if matches!(resolve(target), CType::FuncPtr { .. }) {
                // A pointer to a function pointer is an address that holds
                // an address — the slot a loaded table writes into. The fn
                // on the other side of it is a question of how the program
                // uses the slot, not of what the slot is.
                return Some("rawptr".to_string());
            }
            // A pointer to something with no Dux body (an opaque struct, a
            // clang-internal record) is still a pointer: it crosses as a
            // bare address rather than not crossing at all.
            let inner = match spelling(ctx, target) {
                Some(inner) => inner,
                None if matches!(
                    resolve(target),
                    CType::Opaque(_) | CType::Struct(_) | CType::Union(_)
                ) =>
                {
                    return Some("rawptr".to_string());
                }
                None => return None,
            };
            return Some(format!("Option<*{inner}>"));
        }
        CType::Struct(name) | CType::Union(name) => {
            // The name means a record only where the record was written
            // down: a struct a macro named without ever declaring it has no
            // Dux body, and a pointer to one is the address it pretends to
            // be — which is how a Vulkan handle crosses. An anonymous one
            // answers under its position-name.
            if !ctx.has_record(ty) {
                return None;
            }
            if !is_plain_name(name) {
                return ctx.anon.get(name.as_str()).cloned();
            }
            return Some(name.clone());
        }
        CType::Enum(name) => {
            return spelling(ctx, ctx.enum_int(name)?);
        }
        CType::Array(element, count) => {
            let inner = spelling(ctx, element)?;
            return Some(format!("[{inner}, {count}]"));
        }
        CType::FuncPtr {
            params,
            returns,
            variadic,
        } => {
            if *variadic {
                return None;
            }
            let mut parts = Vec::new();
            for param in params {
                parts.push(spelling(ctx, param)?);
            }
            return Some(match returns.as_deref() {
                None | Some(CType::Void) => format!("fn({})", parts.join(", ")),
                Some(ty) => format!("fn({}) -> {}", parts.join(", "), spelling(ctx, ty)?),
            });
        }
        CType::Typedef(name, underlying) => {
            if let Some(direct) = exact_width(name) {
                return Some(direct.to_string());
            }
            // A name the table emitted is a name Dux may use; one it had to
            // drop (clang's `__`-guarded internals) is see-through to what
            // it meant.
            if ctx.typedefs.contains(name) || ctx.records.contains(name) {
                return Some(name.clone());
            }
            return spelling(ctx, underlying);
        }
        CType::Opaque(_) => return None,
    };
    Some(simple.to_string())
}
