//! The type checker. Where the resolver proves that names exist, this pass
//! proves that values fit: the D25 conversion lattice, untyped literals,
//! conditions, and the `fn` signature contract.
//!
//! The rule that keeps this pass honest is the same one the resolver lives
//! by: report only what is provably wrong *today*. Anything a later
//! milestone owns (struct fields in depth, patterns, generic instantiation,
//! C types, pointer targets) gets [`Ty::Opaque`], which never errors. A
//! checker that guesses is worse than a checker that waits.

use std::collections::{HashMap, HashSet};

use crate::names::{argument_names, no_names_written, nothing_to_name};
use crate::sums::{self, Payload, Shape};
use dux_ast::{
    AssignOp, BinaryOp, Block, Decl, Expr, FieldPattern, ForKind, ImplDecl, MatchArm, Param,
    Pattern, Program, Stmt, Type, TypeAliasDecl, UnaryOp,
};

/// A variant's payload once an instantiation has filled it in.
use dux_diag::code;
use dux_diag::{closest_names, similar_name, Diagnostic};
use dux_source::Span;

/// The C integer types, distinct from Dux's own (D18): `c_long` is not `i64`
/// even where the widths agree, so an LLP64 or a 32-bit `time_t` build is a
/// type error rather than quietly wrong bytes. The widths are the host C
/// ABI's — LP64 here — because a hand-written declaration says what the C
/// says, and C on this machine means LP64. A future `c_import` reads
/// widths from clang instead of assuming them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CInt {
    Char,
    SChar,
    UChar,
    Short,
    UShort,
    Int,
    UInt,
    Long,
    ULong,
    LongLong,
    ULongLong,
    Bool,
}

impl CInt {
    pub fn spelled(self) -> &'static str {
        match self {
            CInt::Char => "c_char",
            CInt::SChar => "c_schar",
            CInt::UChar => "c_uchar",
            CInt::Short => "c_short",
            CInt::UShort => "c_ushort",
            CInt::Int => "c_int",
            CInt::UInt => "c_uint",
            CInt::Long => "c_long",
            CInt::ULong => "c_ulong",
            CInt::LongLong => "c_long_long",
            CInt::ULongLong => "c_ulong_long",
            CInt::Bool => "c_bool",
        }
    }

    pub fn width(self) -> u32 {
        match self {
            CInt::Char | CInt::SChar | CInt::UChar | CInt::Bool => 8,
            CInt::Short | CInt::UShort => 16,
            CInt::Int | CInt::UInt => 32,
            CInt::Long | CInt::ULong | CInt::LongLong | CInt::ULongLong => 64,
        }
    }

    pub fn signed(self) -> bool {
        // `char` is signed on this target, which is what the spelling promises
        // until an import asks clang.
        matches!(
            self,
            CInt::Char | CInt::SChar | CInt::Short | CInt::Int | CInt::Long | CInt::LongLong
        )
    }
}

/// A type as the checker sees it. Primitives mirror the codegen lattice so
/// the two passes can never disagree about `lossless`; `IntConst` and
/// `FloatConst` are the untyped literals of D17, which adopt an integer or
/// float target when the value fits and default to `i32`/`f64` otherwise.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Bool,
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    /// A C integer: its own type, never interchangeable with `i8`..`i64`
    /// without a written `as` (D18).
    C(CInt),
    F32,
    F64,
    /// C's `long double`: its own shape, wider than either IEEE float, and
    /// no IEEE shape at all. It exists so a header's widest float can cross
    /// the boundary whole; the arithmetic lattice keeps out of it, and a
    /// value of it copies, sits, is addressed and converts, but computes
    /// nothing.
    CLongDouble,
    Str,
    Ptr,
    /// `*T`: a non-null pointer with a known target. `rawptr` is `Ptr`.
    Targeted(Box<Ty>),
    Unit,
    IntConst(i128),
    FloatConst(f64),
    Array(Box<Ty>),
    /// `[]T`: a `{ data, len }` view over elements of `T`.
    Slice(Box<Ty>),
    /// `(A, B)`: anonymous, positional, a value that copies. Structural like
    /// the `type` aliases it can be made of — two written the same are one.
    Tuple(Vec<Ty>),
    /// `fn(A) -> B`: the shape of a `fn` value — one word, one address. A
    /// slot that holds one is a type like any other: what is written into
    /// it must answer to it.
    Function {
        params: Vec<Ty>,
        result: Box<Ty>,
    },
    Struct(String),
    /// A declared `enum`, with the arguments it was made of: `Shape` carries
    /// none, `Option<i32>` carries the one. Nominal, like a record.
    Enum {
        name: String,
        args: Vec<Ty>,
    },
    /// A generic `struct` made concrete: `Pair<i32, string>`. Nominal like a
    /// record, and the arguments say what its fields were filled with.
    Instance {
        name: String,
        args: Vec<Ty>,
    },
    /// `return`, `break`, `panic`: a value that cannot arrive, so an arm that
    /// ends in one has whatever type the other arms agree on (DESIGN 4.5).
    Never,
    /// A type parameter written with a bound: `T: Show`. Everything a bounded
    /// parameter may do is written by its bounds — a method of one of them, or
    /// nothing at all — so a body is checked once, where it is defined, and
    /// again at each call that says what the parameter stands for.
    Param {
        name: String,
        bounds: Vec<String>,
    },
    /// Unknown to the checker today: an imported or C type, a generic
    /// instantiation, a pointer target, a field of a shape M3 will know.
    /// Silences every rule it touches.
    Opaque,
    /// A type that was left unwritten where the program may leave it
    /// unwritten: a `fn` value's answer, settled by the `return`s that
    /// settle it. Quiet like `Opaque`, and written down once it is known.
    Infer,
    /// The value of a `fn` written where a value goes whose parameters were
    /// left unwritten, by the name of the function it became. Every place
    /// that learns what it holds — a slot, the arguments of a call — answers
    /// the question once; until then the value is quiet.
    Unwritten(String),
}

impl Ty {
    fn name(&self) -> String {
        match self {
            Ty::Bool => "bool".to_string(),
            Ty::C(kind) => kind.spelled().to_string(),
            Ty::I8 => "i8".to_string(),
            Ty::I16 => "i16".to_string(),
            Ty::I32 => "i32".to_string(),
            Ty::I64 => "i64".to_string(),
            Ty::U8 => "u8".to_string(),
            Ty::U16 => "u16".to_string(),
            Ty::U32 => "u32".to_string(),
            Ty::U64 => "u64".to_string(),
            Ty::F32 => "f32".to_string(),
            Ty::F64 => "f64".to_string(),
            Ty::CLongDouble => "c_long_double".to_string(),
            Ty::Str => "string".to_string(),
            Ty::Ptr => "rawptr".to_string(),
            Ty::Targeted(target) => format!("*{}", target.name()),
            Ty::Unit => "()".to_string(),
            Ty::IntConst(value) => format!("integer literal {value}"),
            Ty::FloatConst(value) => format!("float literal {value}"),
            Ty::Array(element) => format!("[{}]", element.name()),
            Ty::Slice(element) => format!("[]{}", element.name()),
            Ty::Tuple(elements) => format!(
                "({})",
                elements.iter().map(Ty::name).collect::<Vec<_>>().join(", ")
            ),
            Ty::Function { params, result } => format!(
                "fn({}){}",
                params.iter().map(Ty::name).collect::<Vec<_>>().join(", "),
                if **result == Ty::Unit {
                    String::new()
                } else {
                    format!(" -> {}", result.name())
                }
            ),
            Ty::Struct(name) => name.clone(),
            Ty::Instance { name, args } if args.is_empty() => name.clone(),
            Ty::Instance { name, args } => format!(
                "{name}<{}>",
                args.iter().map(Ty::name).collect::<Vec<_>>().join(", ")
            ),
            Ty::Enum { name, args } if args.is_empty() => name.clone(),
            Ty::Enum { name, args } => format!(
                "{name}<{}>",
                args.iter().map(Ty::name).collect::<Vec<_>>().join(", ")
            ),
            Ty::Never => "never".to_string(),
            Ty::Param { name, .. } => name.clone(),
            Ty::Opaque => "<opaque>".to_string(),
            Ty::Infer => "nothing written".to_string(),
            Ty::Unwritten(_) => "a `fn` waiting for its types".to_string(),
        }
    }

    fn is_integral(&self) -> bool {
        matches!(
            self,
            Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64 | Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64 | Ty::C(_)
        )
    }

    fn is_signed(&self) -> bool {
        match self {
            Ty::C(kind) => kind.signed(),
            _ => matches!(self, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64),
        }
    }

    fn is_float(&self) -> bool {
        matches!(self, Ty::F32 | Ty::F64)
    }

    /// `*T` or `rawptr`: both hold an address.
    fn is_pointer(&self) -> bool {
        matches!(self, Ty::Ptr | Ty::Targeted(_))
    }

    /// A type the checker knows nothing of: an imported or C type, an
    /// unbounded parameter, a shape a later milestone will name. Every rule
    /// that touches one stays silent.
    fn is_quiet(&self) -> bool {
        matches!(
            self,
            Ty::Opaque | Ty::Param { .. } | Ty::Infer | Ty::Unwritten { .. }
        )
    }

    /// Do two types agree? A type the checker does not model — an unbounded
    /// parameter, an imported type, a shape a later milestone owns — agrees
    /// with anything, because nothing here can say otherwise.
    fn same(&self, other: &Ty) -> bool {
        self == other || self.is_quiet() || other.is_quiet()
    }

    /// The parameter this type is, when it is one.
    fn param(&self) -> Option<(&str, &[String])> {
        match self {
            Ty::Param { name, bounds } => Some((name.as_str(), bounds.as_slice())),
            _ => None,
        }
    }

    /// The record a method call reaches through: a record itself, or the
    /// record a pointer aims at.
    /// The record a value is, with the arguments it was made of. A record
    /// written without arguments — which is all an `impl` of a generic record
    /// can say — has none.
    fn record(&self) -> Option<(&String, &[Ty])> {
        match self {
            Ty::Struct(name) => Some((name, &[])),
            Ty::Instance { name, args } | Ty::Enum { name, args } => Some((name, args)),
            _ => None,
        }
    }

    /// What a value is called, with whatever it was made of: a record or a sum
    /// type, either of which an `impl` may extend.
    fn record_owner(&self) -> Option<&String> {
        match self {
            Ty::Struct(name) | Ty::Instance { name, .. } => Some(name),
            Ty::Targeted(target) => target.record_owner(),
            _ => None,
        }
    }

    /// What a pointer points at, when the type says.
    fn target(&self) -> Option<&Ty> {
        match self {
            Ty::Targeted(target) => Some(target),
            _ => None,
        }
    }

    fn is_numeric(&self) -> bool {
        self.is_integral() || self.is_float()
    }

    fn width(&self) -> u32 {
        match self {
            Ty::Bool => 1,
            Ty::C(kind) => kind.width(),
            Ty::I8 | Ty::U8 => 8,
            Ty::I16 | Ty::U16 => 16,
            Ty::I32 | Ty::U32 | Ty::F32 => 32,
            Ty::CLongDouble => 128,
            _ => 64,
        }
    }

    /// An untyped value takes its type from the role it fills; with no role
    /// it defaults exactly as the codegen defaults: small integers to `i32`,
    /// bigger ones up the signed ladder, floats to `f64`.
    fn defaulted(&self) -> Ty {
        match self {
            Ty::IntConst(value) => {
                if (-i32::MAX as i128 - 1..=i32::MAX as i128).contains(value) {
                    Ty::I32
                } else {
                    Ty::I64
                }
            }
            Ty::FloatConst(_) => Ty::F64,
            Ty::Tuple(elements) => Ty::Tuple(elements.iter().map(Ty::defaulted).collect()),
            other => other.clone(),
        }
    }

    /// An untyped literal next to a concrete value takes that type (D17): a
    /// float literal beside an `f32` is an `f32`, so `2.0 + width` stays in
    /// the precision the program asked for. Beside an `f64`, or beside
    /// anything but a float, the literal keeps its own default.
    fn adopt(&self, other: &Ty) -> Ty {
        match self {
            Ty::FloatConst(_) if other.is_float() => other.clone(),
            concrete => concrete.clone(),
        }
    }

    /// Does this literal value fit a target of `self`? Mirrors the signed
    /// limits exactly, so `-128: i8` is fine and `128: i8` is not.
    /// The first and last number a whole-number type holds, so a literal that
    /// walks past its type can be shown the door it walked past.
    fn bounds(&self) -> Option<(i128, i128)> {
        match self {
            Ty::C(kind) => match kind.signed() {
                true => {
                    let limit = 1i128 << (kind.width() - 1);
                    Some((-limit, limit - 1))
                }
                false => Some((0, (1i128 << kind.width()) - 1)),
            },
            Ty::I8 => Some((-128, 127)),
            Ty::I16 => Some((i128::from(i16::MIN), i128::from(i16::MAX))),
            Ty::I32 => Some((i128::from(i32::MIN), i128::from(i32::MAX))),
            Ty::I64 => Some((i128::from(i64::MIN), i128::from(i64::MAX))),
            Ty::U8 => Some((0, 255)),
            Ty::U16 => Some((0, i128::from(u16::MAX))),
            Ty::U32 => Some((0, i128::from(u32::MAX))),
            Ty::U64 => Some((0, i128::from(u64::MAX))),
            _ => None,
        }
    }

    fn fits(&self, value: i128) -> bool {
        match self {
            Ty::C(kind) => match kind.signed() {
                true => {
                    let limit = 1i128 << (kind.width() - 1);
                    -limit <= value && value < limit
                }
                false => value >= 0 && value < 1i128 << kind.width(),
            },
            Ty::Bool => value == 0 || value == 1,
            Ty::I8 => (-128..=127).contains(&value),
            Ty::I16 => (i16::MIN as i128..=i16::MAX as i128).contains(&value),
            Ty::I32 => (i32::MIN as i128..=i32::MAX as i128).contains(&value),
            Ty::I64 => (i64::MIN as i128..=i64::MAX as i128).contains(&value),
            Ty::U8 => (0..=255).contains(&value),
            Ty::U16 => (0..=u16::MAX as i128).contains(&value),
            Ty::U32 => (0..=u32::MAX as i128).contains(&value),
            Ty::U64 => (0..=i128::from(u64::MAX)).contains(&value),
            Ty::F32 | Ty::F64 => true,
            _ => false,
        }
    }

    /// The free conversions of D25: the destination's value set must hold the
    /// source's. Anything else is written `as`, and the checker says so.
    fn lossless(&self, to: &Ty) -> bool {
        if self == to {
            return true;
        }
        if self.is_integral() && to.is_integral() {
            // D18: the C ladder and Dux's ladder are separate. Same width and
            // signedness is not the same type; crossing families is written.
            if matches!(self, Ty::C(_)) != matches!(to, Ty::C(_)) {
                return false;
            }
            return match (self.is_signed(), to.is_signed()) {
                (true, true) | (false, false) => to.width() >= self.width(),
                (false, true) => to.width() > self.width(),
                (true, false) => false,
            };
        }
        if self.is_integral() && to.is_float() {
            return self.width() <= 16 || (self.width() <= 32 && *to == Ty::F64);
        }
        if *self == Ty::F32 && *to == Ty::F64 {
            return true;
        }
        // C's widest float holds every IEEE value the language has (D25):
        // the destination's set swallows the source's whole.
        if self.is_float() && *to == Ty::CLongDouble {
            return true;
        }
        if *self == Ty::Ptr && *to == Ty::Str {
            return true;
        }
        // A pointer fits into its own `Option` through the null niche: every
        // address stays an address, and NULL newly means "nothing". That is
        // the whole reason `Option<*T>` is the C pointer shape — and C says
        // `T *`, which is `Option<*T>` to the last letter.
        if self.is_pointer() && option_of_pointer(to) {
            if let Ty::Enum { args, .. } = to {
                let inner = args.first();
                return inner.is_some_and(|inner| self == inner);
            }
        }
        // An array is a slice that knows its own length, so borrowing its
        // elements as a view loses nothing.
        if let (Ty::Array(element), Ty::Slice(want)) = (self, to) {
            return element == want;
        }
        false
    }
}

/// How many values a variant is made from, in the source's own spelling.
fn payload_arity(payload: &Payload) -> usize {
    match payload {
        Payload::Empty => 0,
        Payload::Tuple(types) => types.len(),
        Payload::Named(fields) => fields.len(),
    }
}

/// How far one arm's pattern reaches into a value. A variant is reached by
/// naming it, and reaches no further than its own payload patterns go, which
/// is what makes `Some(None)` one arm's worth of evidence about
/// `Option<Option<T>>` rather than two.
#[derive(Clone)]
enum Cover {
    /// Nothing at all. The starting point, and the identity of a union.
    Nothing,
    /// Every value of the type: a binder, a wildcard, an `else`.
    Whole,
    /// Some values the checker cannot name: a number matched against a
    /// literal, a range. It is never every value of anything the language can
    /// write a pattern for, which is why `Num(1.0)` alone leaves `Num(_)`
    /// uncovered.
    Some,
    /// These variants, each as far as the pattern written for it reaches.
    Parts(Vec<(String, Cover)>),
    /// What one arm reaches of the several things one variant carries, in the
    /// order the variant lists them.
    Slots(Vec<Cover>),
    /// The arms that each reached one variant part way, kept apart rather than
    /// merged: `Pair(Color::Red, _)` and `Pair(_, Color::Green)` together reach
    /// less than each of them reaches on its own.
    Arms(Vec<Cover>),
}

impl Cover {
    fn one(variant: &str, payload: Cover) -> Cover {
        Cover::Parts(vec![(variant_of_name(variant).to_string(), payload)])
    }

    /// How far the patterns written inside a variant reach into what it
    /// carries: one thing is reached as far as its own pattern reaches, and
    /// several things are kept apart until the arms can be compared.
    fn of_slots(mut reach: Vec<Cover>) -> Cover {
        match reach.len() {
            0 => Cover::Whole,
            1 => reach.remove(0),
            _ => Cover::Slots(reach),
        }
    }

    /// What two patterns reach between them.
    fn joined(self, other: Cover) -> Cover {
        match (self, other) {
            (Cover::Whole, _) | (_, Cover::Whole) => Cover::Whole,
            (Cover::Nothing, other) => other,
            (other, Cover::Nothing) => other,
            (Cover::Arms(mut mine), Cover::Arms(theirs)) => {
                mine.extend(theirs);
                Cover::Arms(mine)
            }
            (Cover::Arms(mut mine), other) => {
                mine.push(other);
                Cover::Arms(mine)
            }
            (other, Cover::Arms(theirs)) => {
                let mut mine = vec![other];
                mine.extend(theirs);
                Cover::Arms(mine)
            }
            (Cover::Slots(mine), Cover::Slots(theirs)) => {
                Cover::Arms(vec![Cover::Slots(mine), Cover::Slots(theirs)])
            }
            (Cover::Slots(mine), other) => Cover::Arms(vec![Cover::Slots(mine), other]),
            (other, Cover::Slots(theirs)) => Cover::Arms(vec![other, Cover::Slots(theirs)]),
            (Cover::Some, _) | (_, Cover::Some) => Cover::Some,
            (Cover::Parts(mut mine), Cover::Parts(theirs)) => {
                for (variant, payload) in theirs {
                    match mine.iter_mut().find(|(name, _)| *name == variant) {
                        Some((_, known)) => *known = known.clone().joined(payload),
                        None => mine.push((variant, payload)),
                    }
                }
                Cover::Parts(mine)
            }
        }
    }

    /// The variants this reaches, however far, which is all a type with named
    /// values and no tree — a `bool` — needs to hear.
    fn names(&self) -> Vec<String> {
        match self {
            Cover::Parts(list) => list.iter().map(|(name, _)| name.clone()).collect(),
            _ => Vec::new(),
        }
    }

    /// Whether nothing is left out.
    fn is_whole(&self) -> bool {
        matches!(self, Cover::Whole)
    }
}

/// What the arms of a `match` reach. An arm with a guard proves nothing about
/// the rest of the type, so a guarded arm marks nothing here.
#[derive(Clone)]
struct Coverage {
    /// Is there anything to prove? A value the checker cannot name has no
    /// variants to enumerate.
    check: bool,
    /// A sum type has a tree to walk; a `bool` has two values and no enum to
    /// say so, and anything else has nothing to enumerate at all.
    enum_name: Option<String>,
    args: Vec<Ty>,
    reach: Cover,
    declared: Vec<(String, bool)>,
    catch_all: bool,
    guarded: bool,
}

impl Coverage {
    /// A subject with no variants of its own.
    fn plain(check: bool) -> Coverage {
        Coverage {
            check,
            enum_name: None,
            args: Vec::new(),
            reach: Cover::Nothing,
            declared: Vec::new(),
            catch_all: false,
            guarded: false,
        }
    }

    /// Say what no arm reaches (E0133). A guarded arm is not evidence, which is
    /// why `Some(x) if x > 0 =>` leaves `Some` unhandled.
    fn finish(self, checker: &mut Checker, subject: &Ty, span: Span) {
        if !self.check || self.catch_all {
            return;
        }
        let missing = match &self.enum_name {
            Some(owner) => checker.holes(owner, &self.args, &self.reach, true),
            None => self
                .declared
                .iter()
                .filter(|(_, covered)| !*covered)
                .map(|(name, _)| name.clone())
                .collect(),
        };
        if missing.is_empty() {
            if !self.declared.is_empty() {
                return;
            }
            // An arm that names a variant of a type the checker cannot walk
            // says nothing about the rest of them. Only when no arm reaches
            // even part of the value is there something true to say.
            if !matches!(self.reach, Cover::Nothing | Cover::Some) {
                return;
            }
            checker.report(
                span,
                Diagnostic::error(
                    code::NON_EXHAUSTIVE,
                    format!(
                        "non-exhaustive patterns: no arm of this `match` reaches a `{}`",
                        subject.name()
                    ),
                )
                .with_label("no pattern covers a value here")
                .with_help(
                    "add an arm that reaches everything the others leave: `_ => panic(\"not yet\")`",
                ),
            );
            return;
        }
        let which = missing
            .iter()
            .map(|variant| format!("`{variant}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let verb = if missing.len() == 1 { "is" } else { "are" };
        checker.report(
            span,
            Diagnostic::error(
                code::NON_EXHAUSTIVE,
                format!("non-exhaustive patterns: {which} {verb} not covered"),
            )
            .with_label(format!(
                "pattern {} not covered",
                missing
                    .iter()
                    .map(|variant| format!("`{variant}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
            .with_help(format!(
                "make sure that every value is handled: add {}",
                missing
                    .iter()
                    .map(|variant| format!("`{variant} => panic(\"not yet\")`"))
                    .collect::<Vec<_>>()
                    .join(" and ")
            )),
        );
    }

    /// Record how far one arm reaches. A `bool` is counted by the literals that
    /// name its two values; a sum type is counted by walking its tree.
    fn mark(&mut self, reach: &Cover) {
        if self.guarded {
            return;
        }
        if matches!(reach, Cover::Whole) {
            self.catch_all = true;
            return;
        }
        if self.enum_name.is_none() {
            for name in reach.names() {
                if let Some((_, covered)) =
                    self.declared.iter_mut().find(|(known, _)| *known == name)
                {
                    *covered = true;
                }
            }
            return;
        }
        self.reach = self.reach.clone().joined(reach.clone());
    }
}

fn variant_of_name(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

/// A pattern for a variant with one of the things it carries left out: the
/// value nobody reached in its place, and a wildcard in every other.
fn filled(
    variant: &str,
    slots: &[(Option<String>, Ty)],
    prefix: &str,
    index: usize,
    hole: &str,
) -> String {
    if let Some((Some(field), _)) = slots.get(index) {
        let rest = if slots.len() > 1 { ", .." } else { "" };
        return format!("{prefix}{variant} {{ {field}: {hole}{rest} }}");
    }
    let parts = (0..slots.len())
        .map(|other| {
            if other == index {
                hole.to_string()
            } else {
                "_".to_string()
            }
        })
        .collect::<Vec<_>>();
    format!("{prefix}{variant}({})", parts.join(", "))
}

/// `Option<*T>`, for any pointer: the shape a C `T *` arrives as, and the
/// shape a C string literal adopts when the slot asks for one.
fn option_of_pointer(ty: &Ty) -> bool {
    matches!(ty, Ty::Enum { name, args } if name == "Option" && args.first().is_some_and(Ty::is_pointer))
}

fn primitive(name: &str) -> Option<Ty> {
    Some(match name {
        "bool" => Ty::Bool,
        "c_char" => Ty::C(CInt::Char),
        "c_schar" => Ty::C(CInt::SChar),
        "c_uchar" => Ty::C(CInt::UChar),
        "c_short" => Ty::C(CInt::Short),
        "c_ushort" => Ty::C(CInt::UShort),
        "c_int" => Ty::C(CInt::Int),
        "c_uint" => Ty::C(CInt::UInt),
        "c_long" => Ty::C(CInt::Long),
        "c_ulong" => Ty::C(CInt::ULong),
        "c_long_long" => Ty::C(CInt::LongLong),
        "c_ulong_long" => Ty::C(CInt::ULongLong),
        "c_bool" => Ty::C(CInt::Bool),
        // C's floats map straight through (DESIGN 5.2): no distinct type and
        // no newtype, because there is only one IEEE shape each. `long double`
        // has no IEEE shape to borrow, so it gets one of its own.
        "c_float" => Ty::F32,
        "c_double" => Ty::F64,
        "c_long_double" => Ty::CLongDouble,
        "i8" | "byte" => Ty::I8,
        "i16" => Ty::I16,
        "i32" | "int" | "rune" => Ty::I32,
        "i64" | "long" | "isize" => Ty::I64,
        "u8" | "char" => Ty::U8,
        "u16" => Ty::U16,
        "u32" | "uint" => Ty::U32,
        "u64" | "usize" => Ty::U64,
        "f32" => Ty::F32,
        "f64" | "float" => Ty::F64,
        "string" => Ty::Str,
        "rawptr" => Ty::Ptr,
        "never" => Ty::Never,
        _ => return None,
    })
}

/// The universe of value-level builtins that never need a `use`.
fn builtin_result(name: &str) -> Option<Ty> {
    match name {
        "print" | "println" => Some(Ty::Unit),
        // Checked where the argument is a type: `make(i32)` is not a call with
        // a value argument, so the shape is picked apart before this.
        "make" => Some(Ty::Ptr),
        "makes" => Some(Ty::Opaque),
        "free" => Some(Ty::Unit),
        // `hash` reads a value's bits, which is what a generic key needs
        // before any type an `impl` can name exists. What counts as hashable
        // is the lowering's question, per concrete type.
        "hash" => Some(Ty::U64),
        // Both assertions stop the program where the condition says no;
        // `assert` only speaks in a debug build, which is the lowering's
        // question, not the checker's.
        "assert" | "assert_always" => Some(Ty::Unit),
        // `panic(reason)` stops the program where it stands: an arm that
        // panics has no type to agree on, because no value comes out of it.
        "panic" => Some(Ty::Never),
        _ => None,
    }
}

/// A function's types as the checker settled them, spelled for the source
/// that left them unwritten: the parameters as they should be written, and
/// the answer as it should be written — nothing where the function answers
/// nothing.
pub(crate) struct Fill {
    pub named: String,
    pub params: Vec<Type>,
    pub return_ty: Option<Type>,
}

#[derive(Clone)]
struct Signature {
    params: Vec<Ty>,
    /// The names the parameters were written with, so an argument may carry one
    /// of them (`pow(base=5)`). A receiver is no argument's to name, so it is
    /// not in here.
    names: Vec<String>,
    /// How many arguments a call must write. A parameter written with a
    /// default may be left out, and only the last ones are written that way.
    required: usize,
    /// How the callee is known at the call site, in the words of a complaint.
    spelled: String,
    result: Ty,
    /// An extern or generic function: the arguments are not checkable yet,
    /// but the call still has a result type.
    check_arguments: bool,
    /// The declaration came from C, where a `char *` is what a string
    /// crosses as: the argument types meet at the boundary, not in the
    /// lattice.
    external: bool,
}

/// A `struct` written with type parameters. Its fields are source types that
/// only mean something once an instantiation says what the parameters are.
#[derive(Clone)]
struct GenericRecord {
    params: Vec<String>,
    fields: Vec<(String, Type)>,
}

/// A method of a generic `impl`. The `impl` carries the parameters, so the
/// method's own signature only means something once a receiver says them.
#[derive(Clone)]
struct GenericMethod {
    params: Vec<String>,
    /// The method's own parameters, which the call must answer even once the
    /// `impl` has answered all of its own.
    method_params: Vec<String>,
    /// What each parameter must stand behind, by the name it is known by.
    bounds: Vec<(String, Vec<String>)>,
    /// How the receiver was written, when there was one.
    receiver: Option<Param>,
    /// How the parameters after the receiver were written.
    declared: Vec<Param>,
    result: Option<Type>,
    body: Block,
}

/// One method a trait names, as it was written.
#[derive(Clone)]
struct TraitMethod {
    /// The trait it belongs to, by the name it is known by.
    named: String,
    /// The method as the trait wrote it. A body here is a default: an `impl`
    /// may leave it alone, and an `impl` can never leave a method with no body
    /// alone.
    decl: dux_ast::FnDecl,
}

/// An `impl` of a trait, kept whole: a call reaches through it for a body, a
/// bound is answered by it, and a default is read with its parameters.
#[derive(Clone)]
struct TraitImpl {
    /// The trait, by the name it is known by.
    named: String,
    /// The type the impl was written for, by the name that type is known by.
    owner: String,
    /// The arguments the `impl` gave the trait, read as the `impl` was read:
    /// `Add<Vec3, Vec3>` holds `Vec3` and `Vec3`.
    args: Vec<Ty>,
    /// The impl's own parameters, in order.
    params: Vec<String>,
    /// What each of them must stand behind, by the name it is known by.
    bounds: Vec<(String, Vec<String>)>,
    /// The methods the impl wrote, as they were written.
    methods: Vec<dux_ast::FnDecl>,
}

/// A call that reaches a method through a trait: the `impl` that brings the
/// trait and the type together, the method as the trait named it, and the body
/// that answers — the impl's own, or the trait's default left standing.
#[derive(Clone)]
struct Through {
    /// The `impl` that answers, when one does: a bounded parameter has the
    /// trait's own declaration and nothing else, which is enough to check a
    /// call and nothing at all to compile one.
    imp: Option<TraitImpl>,
    /// The method as the trait named it.
    asked: TraitMethod,
    /// The body that answers the call.
    decl: dux_ast::FnDecl,
}

/// A `fn` written with type parameters, kept as it was written so every call
/// can be read again with the arguments that call brought.
#[derive(Clone)]
struct GenericFunction {
    type_params: Vec<String>,
    const_params: Vec<String>,
    params: Vec<Type>,
    /// The names the parameters were written with, for an argument that wears
    /// one of them (`first(a=1)`).
    names: Vec<String>,
    result: Option<Type>,
    /// What each type parameter must stand behind, by the name it is known
    /// by. A call that says what the parameter stands for answers for it.
    bounds: Vec<(String, Vec<String>)>,
}

struct Context {
    name: String,
    ty: Ty,
    is_const: bool,
    /// The waiting literal this name stands on, if it stands on one.
    pending: Option<usize>,
}

/// A local binding carrying a literal's value whose machine width the program
/// never wrote down. A use that demands a concrete numeric type settles the
/// cell to that width — the literal is checked to fit at every such use, and
/// the first settled answer stands. Where no use ever answers, the cell falls
/// back to the customary default (`i32` for a small integer, wider where the
/// value demands it, `f64` for a float). Names written over one binding share
/// its cell, so `y := x` keeps `y` and `x` one width.
struct Pending {
    holds: Ty,
    settled: Option<Ty>,
    /// The cell a merged name now answers through.
    alias: Option<usize>,
    /// Every binding standing on this cell, so each gets the answered width
    /// written back into the source.
    names: Vec<(String, Span)>,
}

/// A width the checker settled where the program left one unwritten, kept to
/// be written into the binding after the reading is done.
struct BindingNote {
    function: String,
    name: String,
    span: Span,
    ty: Ty,
}

pub(crate) struct Checker<'a> {
    program: &'a Program,
    /// Every declaration of the program, each with the module it lives in, once.
    /// The checker walks this for nearly every rule it has — every method a body
    /// calls, every bare name that might be a module — and building it is the
    /// same nine-thousand-declaration walk each time. Held in an `Rc` so a walk
    /// can borrow it while the checker itself stays free to answer.
    scoped: std::rc::Rc<Vec<dux_ast::Scoped<'a>>>,
    /// The module whose declaration is being read, written the way a use would
    /// write it. Inside `mod math` a bare name means the module's own first,
    /// which is how `sqrt` gets to be `math.sqrt` without the file saying so.
    home: std::sync::Arc<str>,
    diagnostics: Vec<Diagnostic>,
    functions: HashMap<String, Signature>,
    methods: HashMap<(String, String), Signature>,
    structs: HashMap<String, Vec<(String, Type)>>,
    /// The package each declared struct lives in. A field's type is written
    /// where the struct is, so reading it back needs that home: a `[]Field`
    /// on a foreign record names the foreign package's `Field`, not the
    /// checker's current one.
    struct_homes: HashMap<String, String>,
    /// The fields written with a default, by record: a record value may leave
    /// such a field out, and the default stands for it.
    record_defaults: HashMap<String, Vec<String>>,
    /// Every generic `struct`, by name: its fields name parameters, so they
    /// are kept as source types and read again per instantiation.
    generic_structs: HashMap<String, GenericRecord>,
    /// Every generic `fn`, by name, as written.
    generic_functions: HashMap<String, GenericFunction>,
    /// Methods of a generic `impl`, by the record they extend and their name.
    generic_methods: HashMap<(String, String), GenericMethod>,
    /// Every trait, by the name it is known by: the methods it names, and the
    /// ones it answers for itself.
    traits: HashMap<String, Vec<TraitMethod>>,
    /// Every trait's own parameters, by the name the trait is known by:
    /// `By` for `trait Scale<By>`.
    trait_params: HashMap<String, Vec<String>>,
    /// Every `impl Trait for Type`, in the order they were written.
    impls: Vec<TraitImpl>,
    /// Which of `impls` belong to each type. A method call asks for the impls of
    /// one type, and a program with a few hundred `impl Trait for` blocks and a
    /// few thousand calls should not answer by reading every one of them each
    /// time. The positions come in the order the `impl`s were written, so which
    /// one answers a call is unchanged.
    impl_index: HashMap<String, Vec<usize>>,
    /// The instantiation the body being checked is read under: a type
    /// parameter name means whatever this says it means.
    instantiation: Vec<(String, Ty)>,
    /// A generic body is read once per instantiation, not once per call.
    read_instantiations: HashSet<String>,
    /// The record a method being read belongs to, so a receiver written bare as
    /// `self` has something to hold. `function` reads the owner off the call;
    /// an instantiation has no call to read it from, so it says it here.
    receiver: Option<Ty>,
    aliases: HashMap<String, Type>,
    /// Every `enum` in the file, over the two the universe predeclares.
    enums: HashMap<String, Shape>,
    globals: HashMap<String, Context>,
    /// The written steps between error types: every `impl From` with a
    /// `from` in it, as the pairing its signature spells. `?` consults
    /// these when the failure it holds is not the failure the function
    /// hands back.
    coercions: Vec<(Ty, Ty)>,
    scopes: Vec<Vec<Context>>,
    /// What the rest of a chain written with `.?` stands on: the value an
    /// `Option` may hold, innermost first.
    chains: Vec<Ty>,
    result: Ty,
    in_main: bool,
    /// A `fn` written where a value goes, once the place it landed in has
    /// answered what its unwritten parameters hold.
    filled: HashMap<String, Ty>,
    /// Functions held back from reading: a `fn` whose parameters were left
    /// unwritten can only be read once some use has answered them, and the
    /// answer may arrive in the body of another such function.
    deferred: Vec<(String, dux_ast::FnDecl)>,
    /// The types the checker settled where the program left them unwritten,
    /// spelled for the source, written back once the reading is done.
    fills: HashMap<String, Fill>,
    /// What a function whose answer is unwritten has `return`ed so far.
    returns: Vec<(Ty, Span)>,
    /// The function whose body is being read right now: reading it again,
    /// which a call back into itself would ask for, would never stop.
    reading: std::collections::HashSet<String>,
    /// The literal bindings whose width is still unwritten, cells waiting for
    /// a use to answer them. Drained when the function that made them is read.
    pending: Vec<Pending>,
    /// Cells the literals of the expression being checked are standing on:
    /// the next concrete numeric answer settles them.
    pending_use: Vec<usize>,
    /// The widths the checker answered for bindings, written into the source
    /// once the reading is done.
    binding_notes: Vec<BindingNote>,
    /// The place an assignment is being read, so a value that does not fit it
    /// is said as `a string does not fit the place point.tag writes`.
    slot: Option<String>,
}

impl<'a> Checker<'a> {
    fn new(program: &'a Program) -> Self {
        let mut checker = Checker {
            program,
            scoped: std::rc::Rc::new(program.scoped()),
            home: std::sync::Arc::from(""),
            diagnostics: Vec::new(),
            chains: Vec::new(),
            functions: HashMap::new(),
            methods: HashMap::new(),
            structs: HashMap::new(),
            struct_homes: HashMap::new(),
            record_defaults: HashMap::new(),
            generic_structs: HashMap::new(),
            generic_functions: HashMap::new(),
            generic_methods: HashMap::new(),
            traits: HashMap::new(),
            trait_params: HashMap::new(),
            impls: Vec::new(),
            impl_index: HashMap::new(),
            instantiation: Vec::new(),
            read_instantiations: HashSet::new(),
            receiver: None,
            coercions: Vec::new(),
            aliases: HashMap::new(),
            enums: sums::prelude()
                .into_iter()
                .map(|shape| (shape.name.clone(), shape))
                .collect(),
            globals: HashMap::new(),
            scopes: Vec::new(),
            result: Ty::Unit,
            in_main: false,
            slot: None,
            filled: HashMap::new(),
            deferred: Vec::new(),
            fills: HashMap::new(),
            pending: Vec::new(),
            pending_use: Vec::new(),
            binding_notes: Vec::new(),
            returns: Vec::new(),
            reading: std::collections::HashSet::new(),
        };
        checker.collect_types();
        checker.collect_traits();
        checker.collect_functions();
        checker
    }

    fn collect_types(&mut self) {
        let mut alias_homes: Vec<(String, String)> = Vec::new();
        let scoped = self.scoped.clone();
        for scoped in scoped.iter() {
            self.home = scoped.home.clone();
            let decl = scoped.decl;
            let named = |name: &str| format!("{}{}", scoped.home, name);
            match decl {
                Decl::Struct(decl) => {
                    let fields = decl
                        .fields
                        .iter()
                        .map(|field| (field.name.name.clone(), field.ty.clone()))
                        .collect();
                    let name = named(&decl.name.name);
                    self.struct_homes
                        .insert(name.clone(), scoped.home.to_string());
                    if decl.type_params.is_empty() {
                        let defaults: Vec<String> = decl
                            .fields
                            .iter()
                            .filter(|field| field.default.is_some())
                            .map(|field| field.name.name.clone())
                            .collect();
                        if !defaults.is_empty() {
                            self.record_defaults.insert(name.clone(), defaults);
                        }
                        self.structs.insert(name, fields);
                    } else {
                        self.generic_structs.insert(
                            name,
                            GenericRecord {
                                params: decl
                                    .type_params
                                    .iter()
                                    .map(|param| param.name.name.clone())
                                    .collect(),
                                fields,
                            },
                        );
                    }
                }
                Decl::TypeAlias(TypeAliasDecl {
                    name,
                    type_params,
                    aliased,
                    ..
                }) => {
                    if type_params.is_empty() {
                        let key = named(&name.name);
                        alias_homes.push((key.clone(), scoped.home.to_string()));
                        self.aliases.insert(key, aliased.clone());
                    }
                }
                Decl::Enum(decl) => {
                    let mut shape = Shape::from_decl(decl);
                    shape.name = named(&shape.name);
                    self.enums.insert(shape.name.clone(), shape);
                }
                _ => {}
            }
        }
        // What an alias stands for was spelled the way its module spells it:
        // say where those names live — once every type of the program has
        // been collected — so a reader in another module lands on the same
        // type the alias's own module means.
        for (key, home) in alias_homes.iter() {
            if let Some(target) = self.aliases.get(key).cloned() {
                let named = self.named_in(home, &target);
                self.aliases.insert(key.clone(), named);
            }
        }
        self.home = std::sync::Arc::from("");
    }

    /// One type, with every name it says written where it lives: `Camera3D`
    /// said inside `rl` is `rl.Camera3D` to everyone else. An alias keeps its
    /// meaning for every reader, however far from the module that wrote it.
    fn named_in(&self, home: &str, ty: &Type) -> Type {
        match ty {
            Type::Named { name, args, span } => Type::Named {
                name: if name.contains('.') || home.is_empty() {
                    name.clone()
                } else {
                    let spelled = format!("{home}{name}");
                    if self.structs.contains_key(&spelled)
                        || self.generic_structs.contains_key(&spelled)
                        || self.enums.contains_key(&spelled)
                        || self.aliases.contains_key(&spelled)
                    {
                        spelled
                    } else {
                        name.clone()
                    }
                },
                args: args.iter().map(|arg| self.named_in(home, arg)).collect(),
                span: *span,
            },
            Type::Pointer { pointee, span } => Type::Pointer {
                pointee: Box::new(self.named_in(home, pointee)),
                span: *span,
            },
            Type::Array { element, len, span } => Type::Array {
                element: Box::new(self.named_in(home, element)),
                len: len.clone(),
                span: *span,
            },
            Type::Slice { element, span } => Type::Slice {
                element: Box::new(self.named_in(home, element)),
                span: *span,
            },
            Type::Tuple { elements, span } => Type::Tuple {
                elements: elements.iter().map(|e| self.named_in(home, e)).collect(),
                span: *span,
            },
            Type::Function {
                params,
                return_ty,
                span,
            } => Type::Function {
                params: params.iter().map(|p| self.named_in(home, p)).collect(),
                return_ty: return_ty.as_ref().map(|r| Box::new(self.named_in(home, r))),
                span: *span,
            },
            other => other.clone(),
        }
    }

    fn collect_functions(&mut self) {
        let scoped = self.scoped.clone();
        for entry in scoped.iter() {
            let Decl::Fn(function) = entry.decl else {
                continue;
            };
            self.home = entry.home.clone();
            let named = format!("{}{}", entry.home, function.name.name);
            let signature = self.signature(function, false);
            if !function.type_params.is_empty() {
                let mut type_params = Vec::new();
                let mut const_params = Vec::new();
                for param in &function.type_params {
                    if param.is_const {
                        const_params.push(param.name.name.clone());
                    } else {
                        type_params.push(param.name.name.clone());
                    }
                }
                self.generic_functions.insert(
                    named.clone(),
                    GenericFunction {
                        bounds: self.stand_behind(&function.type_params),
                        type_params,
                        const_params,
                        params: function.params.iter().map(|p| p.ty.clone()).collect(),
                        names: function
                            .params
                            .iter()
                            .map(|p| p.name.name.clone())
                            .collect(),
                        result: function.return_ty.clone(),
                    },
                );
            }
            self.functions.insert(named, signature);
        }
        self.home = std::sync::Arc::from("");
        for entry in scoped.iter() {
            let Decl::Extern(extern_block) = entry.decl else {
                continue;
            };
            self.home = entry.home.clone();
            for function in &extern_block.functions {
                let signature = self.signature(function, true);
                self.functions
                    .insert(format!("{}{}", entry.home, function.name.name), signature);
            }
        }
        self.home = std::sync::Arc::from("");
    }

    fn signature(&self, function: &dux_ast::FnDecl, external: bool) -> Signature {
        let params = function
            .params
            .iter()
            .map(|param| self.resolve_type(&param.ty))
            .collect();
        let result = match &function.return_ty {
            Some(ty) => self.resolve_type(ty),
            None => Ty::Unit,
        };
        let names = function
            .params
            .iter()
            .map(|param| param.name.name.clone())
            .collect();
        Signature {
            params,
            names,
            required: crate::needed(function),
            spelled: function.name.name.clone(),
            result,
            // A C declaration checks the arguments it declares; only what
            // comes past the written list — the `...` of it — goes unchecked.
            check_arguments: function.type_params.is_empty(),
            external,
        }
    }

    fn resolve_type(&self, ty: &Type) -> Ty {
        let instantiation = self.instantiation.as_slice();
        self.resolve_type_in(ty, 0, instantiation)
    }

    /// A field's declared type, read under the home of the struct that
    /// wrote it. Names inside the field mean what they meant where the
    /// struct was declared.
    fn resolve_field(&mut self, owner: &str, ty: &Type) -> Ty {
        let home = self.struct_homes.get(owner).cloned().unwrap_or_default();
        let saved = std::mem::take(&mut self.home);
        self.home = std::sync::Arc::from(home);
        let resolved = self.resolve_type(ty);
        self.home = saved;
        resolved
    }

    /// A source type, with the enclosing enum's parameters replaced by the
    /// arguments of an instantiation. A parameter name is only a type while
    /// that substitution is in hand, which is why it travels as a binding.
    /// The name a written name answers to. A module's own declarations are
    /// known by where they live, and are written bare from inside it.
    fn at_home(&self, name: &str, known: impl Fn(&str) -> bool) -> String {
        let named = format!("{}{name}", self.home);
        if !self.home.is_empty() && known(&named) {
            return named;
        }
        name.to_string()
    }

    fn resolve_type_in(&self, ty: &Type, depth: u32, params: &[(String, Ty)]) -> Ty {
        if depth > 8 {
            return Ty::Opaque;
        }
        match ty {
            Type::ImplTrait { .. } => Ty::Opaque,
            Type::Named { name, args, .. } => {
                if args.is_empty() {
                    if let Some((_, to)) = params.iter().find(|(known, _)| known == name) {
                        return to.clone();
                    }
                }
                if let Some(primitive) = primitive(name) {
                    return primitive;
                }
                let named = self.at_home(name, |spelling| {
                    self.enums.contains_key(spelling)
                        || self.structs.contains_key(spelling)
                        || self.generic_structs.contains_key(spelling)
                        || self.aliases.contains_key(spelling)
                });
                let name: &str = named.as_str();
                if let Some(shape) = self.enums.get(name) {
                    let resolved: Vec<Ty> = args
                        .iter()
                        .map(|arg| self.resolve_type_in(arg, depth + 1, params))
                        .collect();
                    // `Option` without its argument is a value the checker has
                    // to learn from context, so an omission stays silent.
                    if !shape.takes(args.len()) {
                        return Ty::Opaque;
                    }
                    return Ty::Enum {
                        name: name.to_string(),
                        args: resolved,
                    };
                }
                if !args.is_empty() {
                    if let Some(record) = self.generic_structs.get(name) {
                        if record.params.len() != args.len() {
                            return Ty::Opaque;
                        }
                        return Ty::Instance {
                            name: name.to_string(),
                            args: args
                                .iter()
                                .map(|arg| self.resolve_type_in(arg, depth + 1, params))
                                .collect(),
                        };
                    }
                    return Ty::Opaque;
                }
                if self.structs.contains_key(name) {
                    return Ty::Struct(name.to_string());
                }
                match self.aliases.get(name) {
                    Some(target) => self.resolve_type_in(target, depth + 1, params),
                    None => Ty::Opaque,
                }
            }
            Type::Pointer { pointee, .. } => {
                let target = self.resolve_type_in(pointee, depth + 1, params);
                if target == Ty::Opaque {
                    Ty::Ptr
                } else {
                    Ty::Targeted(Box::new(target))
                }
            }
            Type::Array { element, .. } => {
                Ty::Array(Box::new(self.resolve_type_in(element, depth + 1, params)))
            }
            Type::Slice { element, .. } => {
                Ty::Slice(Box::new(self.resolve_type_in(element, depth + 1, params)))
            }
            Type::Tuple { elements, .. } if elements.is_empty() => Ty::Unit,
            Type::Tuple { elements, .. } => Ty::Tuple(
                elements
                    .iter()
                    .map(|element| self.resolve_type_in(element, depth + 1, params))
                    .collect(),
            ),
            Type::Function {
                params: slot_params,
                return_ty,
                ..
            } => Ty::Function {
                params: slot_params
                    .iter()
                    .map(|param| self.resolve_type_in(param, depth + 1, params))
                    .collect(),
                result: Box::new(match return_ty {
                    Some(ty) => self.resolve_type_in(ty, depth + 1, params),
                    None => Ty::Unit,
                }),
            },
            Type::ConstArgument { .. } => Ty::Opaque,
            Type::Infer { .. } => Ty::Infer,
            Type::Error { .. } => Ty::Opaque,
        }
    }

    /// Type arguments written at a use are the one part of generics this build
    /// does not read yet (M5). The arguments are still walked, so a fault inside
    /// one is not lost, and the answer is the type the name has without them —
    /// which is why the build has to say so rather than carry on.
    /// `Pair<i32, string> { first: 1, second: "one" }`: the arguments fill the
    /// record's fields in, and what was written has to fit what they became.
    fn generic_record_value(
        &mut self,
        name: &str,
        record: &GenericRecord,
        args: &[Type],
        fields: &[(dux_ast::Ident, Expr)],
        span: Span,
        expected: Option<&Ty>,
    ) -> Ty {
        // The arguments are written in the scope of the call, so they are read
        // there; only the record's own fields are read under them.
        let mut made_of: Vec<Ty> = Vec::new();
        if args.len() == record.params.len() {
            for arg in args {
                made_of.push(self.resolve_type(arg));
            }
        }
        let saved = std::mem::take(&mut self.instantiation);
        if made_of.len() == record.params.len() {
            for (param, ty) in record.params.iter().zip(&made_of) {
                self.instantiation.push((param.clone(), ty.clone()));
            }
        } else if let Some(Ty::Instance {
            name: owner,
            args: known,
        }) = expected
        {
            if owner == name && known.len() == record.params.len() {
                for (param, ty) in record.params.iter().zip(known) {
                    made_of.push(ty.clone());
                    self.instantiation.push((param.clone(), ty.clone()));
                }
            }
        }
        if made_of.len() != record.params.len() {
            made_of.clear();
        }
        for (field, value) in fields {
            let declared = record
                .fields
                .iter()
                .find(|(known, _)| known == &field.name)
                .map(|(_, ty)| ty.clone());
            match declared {
                Some(declared) => {
                    let want = self.resolve_field(name, &declared);
                    if want == Ty::Opaque {
                        let _ = self.infer(value);
                    } else {
                        self.expect(value, &want);
                    }
                }
                None => {
                    let _ = self.infer(value);
                    self.missing_field(name, &field.name, field.span);
                }
            }
        }
        self.instantiation = saved;
        let _ = span;
        Ty::Instance {
            name: name.to_string(),
            args: made_of,
        }
    }

    /// A call of a generic function. The type parameters are answered either
    /// as written (`max<i64>`) or read off the arguments (`max(3, 7)`), and
    /// the body is then read once with those types in it: an instantiation
    /// that cannot work is said here, at the call that asked for it.
    fn generic_call(
        &mut self,
        name: &str,
        generic: &GenericFunction,
        written: &[Type],
        args: &[Expr],
        span: Span,
    ) -> Ty {
        let named: Vec<&str> = generic.names.iter().map(|name| name.as_str()).collect();
        for complaint in argument_names(name, &named, args) {
            self.diagnostics.push(complaint);
        }
        if generic.params.len() != args.len() {
            // The resolver counts the arguments of a call by name and says so;
            // the checker reads what it can and says nothing twice.
            for argument in args {
                let _ = self.infer(argument);
            }
            return Ty::Opaque;
        }
        let saved = std::mem::take(&mut self.instantiation);
        let bound = self.substitution_for(generic, name, written, args, span);
        self.instantiation = bound.clone();
        let answered = self.bounds_answered(&generic.bounds.clone(), span);
        for (declared, argument) in generic.params.iter().zip(args) {
            let param = self.resolve_type(declared);
            if param == Ty::Opaque {
                let _ = self.infer(argument);
            } else {
                self.expect(argument, &param);
            }
        }
        let result = generic
            .result
            .as_ref()
            .map(|ty| self.resolve_type(ty))
            .unwrap_or(Ty::Unit);
        if answered {
            self.read_instantiation(name, &bound, span);
        }
        self.instantiation = saved;
        result
    }

    /// What the type parameters of a generic call were asked to be. Written
    /// arguments answer directly; otherwise they are read off what the call
    /// actually passed, one declared parameter type at a time.
    fn substitution_for(
        &mut self,
        generic: &GenericFunction,
        name: &str,
        written: &[Type],
        args: &[Expr],
        span: Span,
    ) -> Vec<(String, Ty)> {
        let mut bound: Vec<(String, Ty)> = Vec::new();
        if !written.is_empty() {
            let asked = generic.type_params.len() + generic.const_params.len();
            if asked != written.len() {
                self.report(
                    span,
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`{name}` is written over {asked} parameter{}",
                            if asked == 1 { "" } else { "s" }
                        ),
                    )
                    .with_note(format!(
                        "`{name}` takes {} and {} type parameters, and this call gives {}",
                        generic.type_params.len(),
                        generic.const_params.len(),
                        written.len()
                    )),
                );
            }
            let mut types = generic.type_params.iter();
            let mut consts = generic.const_params.iter();
            for arg in written {
                match arg {
                    // A `const` parameter takes a value, and the checker's
                    // lattice has no lengths to answer with: `[f32; N]` is
                    // `Ty::Array(f32)` either way. The value is codegen's.
                    Type::ConstArgument { .. } => {
                        let _ = consts.next();
                    }
                    other => {
                        if let Some(param) = types.next() {
                            let ty = self.resolve_type(other);
                            bound.push((param.clone(), ty));
                        }
                    }
                }
            }
            return bound;
        }
        for (declared, argument) in generic.params.iter().zip(args) {
            let seen = self.infer(argument);
            // A type parameter answers with a concrete type; a waiting
            // literal answering for it takes its default.
            self.settle_uses();
            self.fill(&generic.type_params, declared, &seen, &mut bound);
        }
        bound
    }

    /// One declared parameter type against what the call passed, binding the
    /// parameters that type mentions. A literal has not chosen a type yet, so
    /// it adopts its default (D17).
    fn fill(&self, params: &[String], declared: &Type, seen: &Ty, bound: &mut Vec<(String, Ty)>) {
        let seen = seen.defaulted();
        if seen == Ty::Opaque {
            return;
        }
        let asks = |name: &str| {
            params.iter().any(|param| param == name)
                && !bound.iter().any(|(known, _)| known == name)
        };
        match declared {
            Type::Named { name, args, .. } if args.is_empty() => {
                if asks(name) {
                    bound.push((name.clone(), seen));
                }
            }
            Type::Named { args, .. } => {
                let inner: &[Ty] = match &seen {
                    Ty::Enum { args, .. } | Ty::Instance { args, .. } => args,
                    _ => &[],
                };
                for (declared, seen) in args.iter().zip(inner) {
                    self.fill(params, declared, seen, bound);
                }
            }
            Type::Pointer { pointee, .. } => {
                if let Ty::Targeted(target) = &seen {
                    self.fill(params, pointee, target, bound);
                }
            }
            Type::Array { element, .. } => {
                if let Ty::Array(target) = &seen {
                    self.fill(params, element, target, bound);
                }
            }
            Type::Slice { element, .. } => {
                if let Ty::Slice(target) = &seen {
                    self.fill(params, element, target, bound);
                }
            }
            Type::Function {
                params: slot,
                return_ty,
                ..
            } => {
                if let Ty::Function {
                    params: given,
                    result,
                } = &seen
                {
                    for (declared, given) in slot.iter().zip(given) {
                        self.fill(params, declared, given, bound);
                    }
                    if let Some(returned) = return_ty {
                        self.fill(params, returned, result, bound);
                    }
                }
            }
            _ => {}
        }
    }

    /// Read a generic body with one instantiation's types in it. Which `T` is
    /// asked for decides whether a body that never worked for any `T` works
    /// here, and only this reading can say (DESIGN 10).
    fn read_instantiation(&mut self, name: &str, bound: &[(String, Ty)], span: Span) {
        let arguments = bound
            .iter()
            .map(|(_, ty)| ty.name())
            .collect::<Vec<_>>()
            .join(", ");
        let asked = format!("{name}<{arguments}>");
        let program = self.program;
        let Some(declaration) = program.find_function(name) else {
            return;
        };
        let result = declaration
            .return_ty
            .as_ref()
            .map(|ty| self.resolve_type(ty))
            .unwrap_or(Ty::Unit);
        self.read_body(
            &declaration.params,
            &result,
            &declaration.body,
            &asked,
            name,
            span,
        );
    }

    /// Read a body once in the types one thing asked it to be, so a body that
    /// does not work out for them is said where they were asked for. The
    /// parameters are already read through the substitution in hand.
    fn read_body(
        &mut self,
        declared: &[Param],
        result: &Ty,
        body: &Block,
        asked: &str,
        name: &str,
        span: Span,
    ) {
        if !self.read_instantiations.insert(asked.to_string()) {
            return;
        }
        let mut locals = Vec::new();
        for param in declared {
            let mut ty = self.resolve_type(&param.ty);
            // A receiver written bare as `self` names no type, so nothing here
            // answers it; what it holds is the method's own record, pointed at
            // or not exactly as the receiver was written.
            if param.name.name == "self" && ty == Ty::Opaque {
                if let Some(owner) = &self.receiver {
                    ty = match &param.ty {
                        Type::Pointer { .. } => Ty::Targeted(Box::new(owner.clone())),
                        _ => owner.clone(),
                    };
                }
            }
            locals.push((param.name.name.clone(), ty));
        }
        let result = result.clone();
        let said: Vec<(&'static str, String, u32)> = self
            .diagnostics
            .iter()
            .map(|done| {
                (
                    done.code,
                    done.message.clone(),
                    done.span.map_or(0, |s| s.start),
                )
            })
            .collect();
        let saved_result = std::mem::replace(&mut self.result, result);
        let saved_main = std::mem::replace(&mut self.in_main, false);
        let mark = self.diagnostics.len();
        self.scopes.push(Vec::new());
        for (name, ty) in locals {
            if let Some(scope) = self.scopes.last_mut() {
                scope.push(Context {
                    name,
                    ty,
                    is_const: false,
                    pending: None,
                });
            }
        }
        self.block(body);
        self.scopes.pop();
        self.result = saved_result;
        self.in_main = saved_main;
        let mut fresh = self.diagnostics.split_off(mark);
        fresh.retain(|late| {
            !said.iter().any(|(code, message, start)| {
                late.code == *code
                    && late.message == *message
                    && late.span.map_or(0, |s| s.start) == *start
            })
        });
        self.diagnostics.extend(fresh);
        for late in &mut self.diagnostics[mark..] {
            let note = format!("in the instantiation of `{asked}`, in the body of `{name}`");
            late.span = Some(span);
            late.note = Some(match late.note.take() {
                Some(already) => format!("{note}; {already}"),
                None => note,
            });
        }
    }

    fn report(&mut self, span: Span, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic.with_span(span));
    }

    /// Read a function that was held back, at the moment some use first
    /// needs what it answers — when its types have been answered and its
    /// body is not already being read.
    fn ensure_read(&mut self, named: &str) {
        if self.reading.contains(named) || !self.filled.contains_key(named) {
            return;
        }
        let Some(index) = self
            .deferred
            .iter()
            .position(|(home, function)| format!("{home}{}", function.name.name) == named)
        else {
            return;
        };
        let (home, function) = self.deferred.remove(index);
        let saved = std::mem::replace(&mut self.home, std::sync::Arc::from(home));
        self.function(&function, None, &Ty::Unit);
        self.home = saved;
    }

    /// The shape a `fn` value has when its name is read: the one its
    /// parameters were answered with, or the one its declaration says.
    fn shape_of(&mut self, named: &str) -> Option<Ty> {
        if let Some(shape) = self.filled.get(named).cloned() {
            return Some(shape);
        }
        let signature = self.functions.get(named).cloned()?;
        if !signature.check_arguments {
            return None;
        }
        Some(Ty::Function {
            params: signature.params,
            result: Box::new(signature.result),
        })
    }

    /// A `fn` written where a value goes may leave its parameters and its
    /// answer unwritten. The place it lands in knows both: read them off it,
    /// say what it does not know, and settle the function's shape for good.
    fn fill_written_function(&mut self, named: &str, asked: &Ty, span: Span) {
        let Ty::Function {
            params: wanted,
            result: answer,
        } = asked
        else {
            return;
        };
        // A slot that could not answer the first time — a generic the call
        // had not settled yet — may know better the second: an answer still
        // unwritten is filled anew, and one already told stands.
        if let Some(Ty::Function { result, .. }) = self.filled.get(named) {
            if **result != Ty::Infer || answer.is_quiet() {
                return;
            }
        }
        let program = self.program;
        let Some(declaration) = program.function_named(named) else {
            return;
        };
        let unwritten = declaration
            .params
            .iter()
            .any(|param| matches!(param.ty, Type::Infer { .. }))
            || matches!(&declaration.return_ty, Some(Type::Infer { .. }));
        if !unwritten {
            return;
        }
        if declaration.params.len() != wanted.len() {
            self.report(
                span,
                Diagnostic::error(
                    code::WRONG_ARITY,
                    format!(
                        "this `fn` takes {}, where a `fn` taking {} is asked for",
                        dux_diag::counted(declaration.params.len(), "argument"),
                        dux_diag::counted(wanted.len(), "argument"),
                    ),
                )
                .with_help("a `fn` written where a value goes answers to the place it lands in"),
            );
            return;
        }
        let table = match self.functions.get(named) {
            Some(signature) => signature.clone(),
            None => return,
        };
        let mut params = table.params.clone();
        let mut spelled_params: Vec<Type> =
            declaration.params.iter().map(|p| p.ty.clone()).collect();
        for (index, parameter) in declaration.params.iter().enumerate() {
            if !matches!(parameter.ty, Type::Infer { .. }) {
                continue;
            }
            let given = wanted[index].defaulted();
            if given.is_quiet() {
                continue;
            }
            let Some(text) = written_as(&given, parameter.span) else {
                continue;
            };
            params[index] = given;
            spelled_params[index] = text;
        }
        let mut result = table.result.clone();
        let mut spelled_return = declaration.return_ty.clone();
        if matches!(&declaration.return_ty, Some(Type::Infer { .. })) {
            let asked = answer.defaulted();
            if !asked.is_quiet() {
                result = asked.clone();
                spelled_return = if asked == Ty::Unit {
                    None
                } else {
                    written_as(&asked, declaration.span)
                };
            }
        }
        let names: Vec<String> = declaration
            .params
            .iter()
            .map(|param| param.name.name.clone())
            .collect();
        let required = crate::needed(declaration);
        let spelled = declaration.name.name.clone();
        self.functions.insert(
            named.to_string(),
            Signature {
                params: params.clone(),
                names,
                required,
                spelled,
                result: result.clone(),
                check_arguments: true,
                external: false,
            },
        );
        self.filled.insert(
            named.to_string(),
            Ty::Function {
                params,
                result: Box::new(result),
            },
        );
        self.fills.insert(
            named.to_string(),
            Fill {
                named: named.to_string(),
                params: spelled_params,
                return_ty: spelled_return,
            },
        );
    }

    /// Join the values a function with an unwritten answer returned. Every
    /// `return` must answer with one type, and a `return` whose type the
    /// checker never learned leaves the question open.
    fn settle_answer(&mut self, returns: &[(Ty, Span)], name: &str) -> Option<Ty> {
        let mut joined: Option<Ty> = None;
        let mut leaning: Option<Span> = None;
        for (ty, span) in returns {
            let ty = ty.defaulted();
            if ty == Ty::Infer {
                leaning.get_or_insert(*span);
                continue;
            }
            if ty == Ty::Opaque {
                // A `return` of something the body already said is broken
                // does not get told twice.
                let told = self.diagnostics.iter().any(|done| {
                    done.severity == dux_diag::Severity::Error && done.span == Some(*span)
                });
                if !told {
                    self.report(
                        *span,
                        Diagnostic::error(
                            code::MISSING_TYPE,
                            format!("`{name}` answers what is not written, and a `return` here does not say it either"),
                        )
                        .with_help("write the answer the function owes: `f(...) -> Type`"),
                    );
                }
                return None;
            }
            match &joined {
                None => joined = Some(ty),
                Some(before) if before == &ty => {}
                Some(before) => {
                    let before = before.clone();
                    self.report(
                        *span,
                        Diagnostic::error(
                            code::TYPE_MISMATCH,
                            format!(
                                "the `return`s of `{name}` must agree: one answers `{}`, another `{}`",
                                before.name(),
                                ty.name()
                            ),
                        ),
                    );
                    return None;
                }
            }
        }
        // A `return` that leans on a call whose own answer is unwritten
        // leans the whole function's answer on it too.
        if let Some(span) = leaning {
            self.report(
                span,
                Diagnostic::error(
                    code::MISSING_TYPE,
                    format!("`{name}` leans its answer on a call that answers nothing written"),
                )
                .with_help("write the answer the function owes: `f(...) -> Type`"),
            );
            return None;
        }
        Some(joined.unwrap_or(Ty::Unit))
    }

    fn define(&mut self, name: &str, ty: Ty, is_const: bool) {
        self.define_cell(name, ty, is_const, None);
    }

    fn define_cell(&mut self, name: &str, ty: Ty, is_const: bool, pending: Option<usize>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(Context {
                name: name.to_string(),
                ty,
                is_const,
                pending,
            });
        }
    }

    /// A binding standing on a waiting literal.
    fn define_pending(&mut self, name: &str, holds: Ty, cell: usize) {
        self.define_cell(name, holds, false, Some(cell));
    }

    fn new_cell(&mut self, holds: Ty, name: &str, span: Span) -> usize {
        self.pending.push(Pending {
            holds,
            settled: None,
            alias: None,
            names: vec![(name.to_string(), span)],
        });
        self.pending.len() - 1
    }

    fn add_name(&mut self, cell: usize, name: &str, span: Span) {
        self.pending[cell].names.push((name.to_string(), span));
    }

    /// The cell a name truly stands on, once any merged names are followed.
    fn root(&self, cell: usize) -> usize {
        let mut at = cell;
        while let Some(next) = self.pending[at].alias {
            at = next;
        }
        at
    }

    /// Join two waiting literals to one cell, so one use answers both names.
    /// A cell whose width is already answered carries the answer over.
    fn share(&mut self, into: usize, with: usize) {
        let (into, with) = (self.root(into), self.root(with));
        if into == with {
            return;
        }
        let keep = if self.pending[into].settled.is_none() && self.pending[with].settled.is_some() {
            with
        } else {
            into
        };
        let gone = if keep == into { with } else { into };
        let moved = std::mem::take(&mut self.pending[gone].names);
        let answered = self.pending[gone].settled.clone();
        self.pending[gone].alias = Some(keep);
        self.pending[keep].names.extend(moved);
        if self.pending[keep].settled.is_none() {
            self.pending[keep].settled = answered;
        }
    }

    fn settled_of(&self, cell: usize) -> Option<Ty> {
        self.pending[self.root(cell)].settled.clone()
    }

    fn holds_of(&self, cell: usize) -> Ty {
        self.pending[self.root(cell)].holds.clone()
    }

    /// Answer a waiting cell with a width, once; the first answer stands.
    fn settle(&mut self, cell: usize, to: Ty) {
        let root = self.root(cell);
        let cell = &mut self.pending[root];
        if cell.settled.is_none() {
            cell.settled = Some(to);
        }
    }

    /// The literals of the expression just read stand where nothing will
    /// answer them: they take the width they would have defaulted to.
    fn settle_uses(&mut self) {
        for cell in std::mem::take(&mut self.pending_use) {
            let root = self.root(cell);
            if self.pending[root].settled.is_none() {
                let to = self.pending[root].holds.defaulted();
                self.pending[root].settled = Some(to);
            }
        }
    }

    /// `shapes.LIMIT`: a `const` or `global` that lives in another module. A
    /// name that means a local, or a field of a value, is not this.
    fn global_of(&self, base: &Expr, name: &str) -> Option<Ty> {
        let holder = match base {
            Expr::Ident { name, .. } => name,
            _ => return None,
        };
        if self.lookup(holder).is_some() {
            return None;
        }
        [
            format!("{}{holder}.{name}", self.home),
            format!("{holder}.{name}"),
        ]
        .into_iter()
        .find_map(|key| self.globals.get(&key))
        .map(|found| found.ty.clone())
    }

    fn lookup(&self, name: &str) -> Option<&Context> {
        self.scopes
            .iter()
            .rev()
            .flat_map(|scope| scope.iter().rev())
            .find(|context| context.name == name)
            .or_else(|| {
                if !self.home.is_empty() {
                    if let Some(found) = self.globals.get(&format!("{}{name}", self.home)) {
                        return Some(found);
                    }
                }
                self.globals.get(name)
            })
    }

    fn error(&mut self, c: &'static str, message: impl Into<String>, span: Span) {
        self.report(span, Diagnostic::error(c, message));
    }

    /// What a chain written through an `Option` answers with. The thing before
    /// `.?` must hold something for the rest to stand on; the rest is read on
    /// the value it holds; and the answer is an `Option` of that — unless the
    /// rest answered with an `Option` itself, which the chain hands along
    /// rather than boxing twice.
    fn through_chain(&mut self, source: &Expr, rest: &Expr, span: Span) -> Ty {
        let held = self.infer(source);
        let inner = match held {
            Ty::Opaque | Ty::Never => return held,
            Ty::Enum { ref name, ref args } if an_option(name) && args.len() == 1 => {
                args[0].clone()
            }
            other => {
                self.error(
                    code::TYPE_MISMATCH,
                    format!(
                        "`.?` reaches through an `Option`, and `{}` is not one",
                        other.name()
                    ),
                    span,
                );
                return Ty::Opaque;
            }
        };
        self.chains.push(inner);
        let reached = self.infer(rest);
        self.chains.pop();
        match reached {
            Ty::Opaque | Ty::Never => reached,
            Ty::Enum { ref name, ref args } if an_option(name) && args.len() == 1 => reached,
            other => Ty::Enum {
                name: "Option".to_string(),
                args: vec![other],
            },
        }
    }

    /// What `a ?? b` answers with: what `a` holds, or what `b` answers with
    /// when there is nothing to take. A stand-in written as an `Option` keeps
    /// the answer an `Option`, which is what lets a row of them be written one
    /// after another.
    fn coalesces(&mut self, held: &Expr, otherwise: &Expr, span: Span) -> Ty {
        let holds = self.infer(held);
        let inner = match holds {
            Ty::Opaque | Ty::Never => return holds,
            Ty::Enum { ref name, ref args } if an_option(name) && args.len() == 1 => {
                args[0].clone()
            }
            Ty::Enum { ref name, .. } if a_result(name) => {
                self.report(
                    span,
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`??` stands in for an `Option` that holds nothing, but a `{}` owes its failure a word",
                            name
                        ),
                    )
                    .with_help("hand the failure back with `?`, or `match` what it carries"),
                );
                return Ty::Opaque;
            }
            other => {
                self.report(
                    span,
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`??` stands in for an `Option` that holds nothing, and `{}` is not one",
                            other.name()
                        ),
                    )
                    .with_help("write an `Option` before `??`, or take the `??` out"),
                );
                return Ty::Opaque;
            }
        };
        let stood = self.infer(otherwise);
        match stood {
            Ty::Opaque | Ty::Never => stood,
            Ty::Enum { ref name, ref args } if an_option(name) && args.len() == 1 => {
                self.coerce(args[0].clone(), &inner, span);
                holds
            }
            other => self.coerce(other, &inner, span),
        }
    }

    /// What to say where `?` stands in a function that cannot take the failure
    /// it hands back. A `Result` failure carries a reason, which an `Option`
    /// answer has nowhere to keep; an `Option` that holds nothing carries
    /// nothing, which is no answer at all for a function that owes a reason.
    fn nowhere_to_hand(&mut self, outcome: &Ty, carries: FailureKind, span: Span) {
        let message = match (carries, outcome) {
            (FailureKind::Carries, Ty::Enum { name, .. })
                if name == "Option" || name.ends_with("::Option") =>
            {
                format!(
                    "`?` hands out a failure that carries a reason, and `{}` has nowhere to keep it",
                    outcome.name()
                )
            }
            (FailureKind::Silent, Ty::Enum { name, args })
                if (name == "Result" || name.ends_with("::Result")) && args.len() == 2 =>
            {
                format!(
                    "`?` on an `Option` has no reason to hand back, and this function owes a `{}` for the way out",
                    args[1].name()
                )
            }
            (_, _) => format!(
                "`?` hands a failure out of the function it stands in, and this one answers with `{}`",
                outcome.name()
            ),
        };
        let help = match carries {
            FailureKind::Carries => {
                "`match` what the failure carries, or answer with a `Result`"
            }
            FailureKind::Silent => {
                "say what a missing value is worth with `??`, or `match` it and return the failure yourself"
            }
        };
        self.report(
            span,
            Diagnostic::error(code::TYPE_MISMATCH, message).with_help(help),
        );
    }

    /// What stands behind `x?`: the success payload of a `Result` or an
    /// `Option`, after a word about the function it stands in. The failure
    /// walks out of the enclosing function unchanged, so the two failure
    /// types must already be one — there is no conversion to invent.
    fn propagates(&mut self, inner: Ty, span: Span) -> Ty {
        let outcome = self.result.clone();
        // A `?` walks a failure out of the function it stands in; while the
        // function's answer is unwritten there is no door for it to walk out.
        if outcome == Ty::Infer
            && matches!(&inner, Ty::Enum { name, .. } if an_option(name) || a_result(name))
        {
            self.report(
                span,
                Diagnostic::error(
                    code::MISSING_TYPE,
                    "`?` has nowhere to hand the failure while the answer is unwritten",
                )
                .with_help("write the answer this function owes: `f(...) -> Option<_>` or `f(...) -> Result<_, E>`"),
            );
            return Ty::Opaque;
        }
        match inner {
            Ty::Opaque | Ty::Never => inner,
            Ty::Enum { ref name, ref args }
                if (name.as_str() == "Result" || name.ends_with("::Result")) && args.len() == 2 =>
            {
                let (error, answer) = (&args[1], &args[0]);
                match &outcome {
                    Ty::Enum {
                        name: outer,
                        args: outer_args,
                    } if (outer == "Result" || outer.ends_with("::Result"))
                        && outer_args.len() == 2 =>
                    {
                        let wants = &outer_args[1];
                        if wants != error && *wants != Ty::Opaque && *error != Ty::Opaque {
                            if self
                                .coercions
                                .iter()
                                .any(|(from, to)| from == error && to == wants)
                            {
                                return answer.clone();
                            }
                            let diagnostic = Diagnostic::error(
                                code::TYPE_MISMATCH,
                                format!(
                                    "`?` hands back an error of type `{}`, but this function returns `{}`",
                                    error.name(),
                                    wants.name()
                                ),
                            )
                            .with_span(span)
                            .with_help(format!(
                                "`impl From<{}, {}>` with a `from` teaches `?` the step",
                                error.name(),
                                wants.name()
                            ));
                            self.report(span, diagnostic);
                            return Ty::Opaque;
                        }
                        answer.clone()
                    }
                    other => {
                        self.nowhere_to_hand(other, FailureKind::Carries, span);
                        Ty::Opaque
                    }
                }
            }
            Ty::Enum { ref name, ref args }
                if (name.as_str() == "Option" || name.ends_with("::Option")) && args.len() == 1 =>
            {
                match &outcome {
                    Ty::Enum {
                        name: outer,
                        args: outer_args,
                    } if (outer == "Option" || outer.ends_with("::Option"))
                        && outer_args.len() == 1 =>
                    {
                        args[0].clone()
                    }
                    other => {
                        self.nowhere_to_hand(other, FailureKind::Silent, span);
                        Ty::Opaque
                    }
                }
            }
            other => {
                self.error(
                    code::TYPE_MISMATCH,
                    format!("`?` walks `Result` and `Option`, not `{}`", other.name()),
                    span,
                );
                Ty::Opaque
            }
        }
    }

    // ---------------------------------------------------------------- types

    /// Check `value` in a position that demands `expected`. Reports the two
    /// failure modes distinctly: a literal that does not reach the type
    /// (E0204), and a typed value the type will not hold for free (E0200).
    fn coerce(&mut self, value: Ty, expected: &Ty, span: Span) -> Ty {
        // A concrete numeric place answers the widths of the literals that
        // stood on it: this is the use a waiting binding was looking for.
        if matches!(value, Ty::IntConst(_) | Ty::FloatConst(_)) {
            let uses: Vec<usize> = std::mem::take(&mut self.pending_use);
            if expected.is_numeric() {
                for cell in uses {
                    self.settle(cell, expected.clone());
                }
            }
        }
        // A `fn` written without its types takes them from the place it
        // lands in, once; what it became is then checked like any other.
        if let Ty::Unwritten(named) = &value {
            if let asked @ Ty::Function { .. } = expected {
                self.fill_written_function(named, asked, span);
                let shape = self.shape_of(named).unwrap_or_else(|| expected.clone());
                return self.coerce(shape, expected, span);
            }
        }
        if expected.is_quiet() || value.is_quiet() {
            return expected.clone();
        }
        if value == Ty::Never {
            return expected.clone();
        }
        match (&value, expected) {
            // A literal read against a waiting literal is read against the
            // width that waiting literal would fall back to.
            (Ty::IntConst(literal), Ty::IntConst(_) | Ty::FloatConst(_)) => {
                let gate = expected.defaulted();
                self.coerce(Ty::IntConst(*literal), &gate, span)
            }
            (Ty::FloatConst(literal), Ty::IntConst(_) | Ty::FloatConst(_)) => {
                let gate = expected.defaulted();
                self.coerce(Ty::FloatConst(*literal), &gate, span)
            }
            (Ty::IntConst(literal), to) if *to == Ty::Bool => {
                self.report(
                    span,
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!("expected `bool`, found the number {literal}"),
                    )
                    .with_label("this place answers `true` or `false`")
                    .with_help(
                        "write `true` or `false`, or compare against what you mean: `value != 0`",
                    ),
                );
                to.clone()
            }
            (Ty::IntConst(literal), to) if to.is_integral() => {
                if to.fits(*literal) {
                    to.clone()
                } else {
                    let mut diagnostic = Diagnostic::error(
                        code::LITERAL_OUT_OF_RANGE,
                        format!("the literal {literal} does not fit a `{}`", to.name()),
                    )
                    .with_label("this number is too big for the type it is asked for");
                    if let Some((first, last)) = to.bounds() {
                        diagnostic = diagnostic
                            .with_note(format!("a `{}` holds {first} through {last}", to.name()));
                    }
                    self.report(span, diagnostic);
                    to.clone()
                }
            }
            (Ty::IntConst(literal), to) if to.is_float() => {
                let _ = literal;
                to.clone()
            }
            (Ty::IntConst(_), to) => {
                self.mismatch(span, expected, &value);
                to.clone()
            }
            (Ty::FloatConst(_), to) if to.is_float() || *to == Ty::CLongDouble => to.clone(),
            (Ty::FloatConst(_), to) => {
                self.report(
                    span,
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!("a float literal does not fit a `{}`", to.name()),
                    )
                    .with_label("this is a float, and the type wants a whole number")
                    .with_help(format!("write `as {}` to state the conversion", to.name())),
                );
                to.clone()
            }
            (Ty::Enum { name, args }, to @ Ty::Enum { .. }) => {
                if !self.enum_fits(name, args, to) {
                    self.mismatch(span, to, &value);
                }
                to.clone()
            }
            (Ty::Tuple(mine), Ty::Tuple(theirs)) if mine.len() == theirs.len() => {
                let theirs = theirs.clone();
                let mut parts = Vec::new();
                for (element, want) in mine.iter().zip(theirs.iter()) {
                    parts.push(self.coerce(element.clone(), want, span));
                }
                Ty::Tuple(parts)
            }
            (mine @ Ty::Function { .. }, theirs @ Ty::Function { .. }) => {
                if shapes_agree(mine, theirs) {
                    return theirs.clone();
                }
                self.mismatch(span, theirs, mine);
                theirs.clone()
            }
            (_, to) => {
                let from = value.defaulted();
                if from == *to {
                    return to.clone();
                }
                let on_the_numeric_lattice = (from.is_numeric() && to.is_numeric())
                    || (from.is_float() && *to == Ty::CLongDouble)
                    || (from == Ty::CLongDouble && to.is_float())
                    || (from == Ty::Ptr && *to == Ty::Str)
                    || (from.is_pointer() && to.is_pointer())
                    || (from.is_pointer() && option_of_pointer(to))
                    || matches!((&from, to), (Ty::Array(element), Ty::Slice(want)) if element == want);
                if !on_the_numeric_lattice {
                    self.mismatch(span, to, &value);
                    return to.clone();
                }
                if from.lossless(to) {
                    to.clone()
                } else {
                    self.report(
                        span,
                        Diagnostic::error(
                            code::LOSSY_CONVERSION,
                            format!(
                                "`{}` does not fit `{}` for free",
                                from.name(),
                                to.name()
                            ),
                        )
                        .with_label("this conversion loses something")
                        .with_help(format!(
                            "state the conversion you mean: `value as {}`",
                            to.name()
                        ))
                        .with_note(
                            "an implicit conversion is allowed only when the destination loses nothing",
                        ),
                    );
                    to.clone()
                }
            }
        }
    }

    /// Can a value of one enum stand where another is wanted? The name is the
    /// type (two look-alike enums are different types); an argument the checker
    /// never learned (`None` alone, a generic left to context) asks for nothing.
    fn enum_fits(&self, name: &str, args: &[Ty], to: &Ty) -> bool {
        let Ty::Enum {
            name: want,
            args: want_args,
        } = to
        else {
            return false;
        };
        if name != want {
            return false;
        }
        if want_args.is_empty() || args.is_empty() {
            return true;
        }
        if args.len() != want_args.len() {
            return false;
        }
        args.iter().zip(want_args).all(|(got, want)| {
            *got == *want || *got == Ty::Opaque || *want == Ty::Opaque || *got == Ty::Never
        })
    }

    fn mismatch(&mut self, span: Span, expected: &Ty, got: &Ty) {
        let from = got.defaulted();
        let written = self.slot.take();
        let diagnostic = match &written {
            Some(place) => Diagnostic::error(
                code::TYPE_MISMATCH,
                format!(
                    "a `{}` does not fit the place `{}` writes",
                    from.name(),
                    place
                ),
            )
            .with_label(format!("this place holds a `{}`", expected.name()))
            .with_help(format!("write a `{}` where the value is", expected.name())),
            None => Diagnostic::error(
                code::TYPE_MISMATCH,
                format!("expected `{}`, found `{}`", expected.name(), from.name()),
            )
            .with_label(format!("expected `{}`", expected.name())),
        };
        self.report(span, diagnostic);
    }

    /// Two arms of an `if` expression must agree on one type.
    fn unify(&mut self, a: Ty, b: Ty, span: Span) -> Ty {
        self.meet(a, b, span, "an `if` value")
    }

    /// Join two branches that must answer with one type. `what` names the
    /// construct, so the complaint reads `the arms of a \`match\` must agree`.
    fn meet(&mut self, a: Ty, b: Ty, span: Span, what: &str) -> Ty {
        if a == Ty::Opaque || b == Ty::Opaque {
            return Ty::Opaque;
        }
        match (&a, &b) {
            (Ty::Never, other) | (other, Ty::Never) => other.clone(),
            (Ty::IntConst(left), Ty::IntConst(right)) => {
                if left == right {
                    Ty::IntConst(*left)
                } else {
                    Ty::I32
                }
            }
            (Ty::FloatConst(_), Ty::FloatConst(_)) => Ty::F64,
            (Ty::IntConst(_), Ty::FloatConst(_)) | (Ty::FloatConst(_), Ty::IntConst(_)) => {
                Ty::FloatConst(0.0)
            }
            (Ty::IntConst(literal), other) | (other, Ty::IntConst(literal)) => {
                let other = other.clone();
                self.coerce(Ty::IntConst(*literal), &other, span)
            }
            (Ty::FloatConst(literal), other) | (other, Ty::FloatConst(literal)) => {
                let other = other.clone();
                self.coerce(Ty::FloatConst(*literal), &other, span)
            }
            (left, right) if left.record().is_some() && right.record().is_some() => {
                let (Some((left_name, left_args)), Some((right_name, right_args))) =
                    (a.record(), b.record())
                else {
                    return self.disagree(&a, &b, span, what);
                };
                if left_name != right_name || left_args.len() != right_args.len() {
                    return self.disagree(&a, &b, span, what);
                }
                // `impl Pair<A, B>` can only ever say `Pair`, so a record
                // whose arguments were never said takes whatever the other
                // side says it was made of.
                if left_args.is_empty() {
                    return b;
                }
                if right_args.is_empty() {
                    return a;
                }
                let mut args = Vec::new();
                for (left, right) in left_args.iter().zip(right_args) {
                    let (left, right) = (left.clone(), right.clone());
                    args.push(self.meet(left, right, span, what));
                }
                // A record and a sum type are different things even when the
                // name and the arguments print the same, so the answer keeps
                // the shape the question was asked in.
                if matches!(a, Ty::Enum { .. }) || matches!(b, Ty::Enum { .. }) {
                    return Ty::Enum {
                        name: left_name.clone(),
                        args,
                    };
                }
                Ty::Instance {
                    name: left_name.clone(),
                    args,
                }
            }
            _ => {
                let a = a.defaulted();
                let b = b.defaulted();
                if a == b {
                    a
                } else {
                    self.disagree(&a, &b, span, what)
                }
            }
        }
    }

    /// Two things that were asked to agree and did not.
    fn disagree(&mut self, a: &Ty, b: &Ty, span: Span, what: &str) -> Ty {
        self.report(
            span,
            Diagnostic::error(
                code::TYPE_MISMATCH,
                format!(
                    "the arms of {what} must agree: expected `{}`, found `{}`",
                    a.name(),
                    b.name()
                ),
            )
            .with_label(format!("expected `{}`", a.name())),
        );
        Ty::Opaque
    }

    // ------------------------------------------------------------- operators

    fn binary(&mut self, op: BinaryOp, lhs: &Expr, rhs: &Expr, span: Span) -> Ty {
        match op {
            BinaryOp::And | BinaryOp::Or => {
                let symbol = if op == BinaryOp::And { "&&" } else { "||" };
                self.condition_operand(lhs, symbol);
                self.condition_operand(rhs, symbol);
                Ty::Bool
            }
            _ => {
                let left = self.infer(lhs);
                let right = self.infer(rhs);
                if let Some(folded) = fold_constants(op, &left, &right) {
                    return folded;
                }
                self.binary_types(op, left, right, span)
            }
        }
    }

    fn condition_operand(&mut self, operand: &Expr, symbol: &str) {
        let ty = self.infer(operand);
        self.require_bool(
            ty,
            operand.span(),
            &format!("`{symbol}` needs `bool` operands"),
        );
    }

    fn require_bool(&mut self, ty: Ty, span: Span, context: &str) {
        if ty == Ty::Opaque || ty == Ty::Bool {
            return;
        }
        if ty == Ty::Unit {
            self.report(
                span,
                Diagnostic::error(
                    code::NOT_BOOLEAN,
                    format!("{context}: this results in nothing"),
                )
                .with_label("expected `bool`, found `()`")
                .with_help(
                    "a condition answers `true` or `false`, so write the test that was meant",
                ),
            );
            return;
        }
        let ty = ty.defaulted();
        self.report(
            span,
            Diagnostic::error(
                code::NOT_BOOLEAN,
                format!("expected `bool`, found `{}`", ty.name()),
            )
            .with_label("this is a condition, so it must answer `true` or `false`")
            .with_note(context)
            .with_help(if ty.is_integral() {
                "compare it against what you mean: `value != 0` is a `bool`"
            } else {
                "write the test that decides the branch"
            }),
        );
    }

    fn binary_types(&mut self, op: BinaryOp, left: Ty, right: Ty, span: Span) -> Ty {
        if let Some(param) = left.param().or(right.param()) {
            let named = param.0;
            self.error(
                code::TYPE_MISMATCH,
                format!("there is no `{}` between `{named}` values", symbol(op)),
                span,
            );
            self.report(
                span,
                Diagnostic::error(
                    code::NOT_A_TRAIT_METHOD,
                    format!(
                        "`{named}` is a bounded parameter, and `{}` is not one of its bounds",
                        symbol(op)
                    ),
                )
                .with_help(format!(
                    "a trait names the operations it gives, so call what `{named}`'s bound names, \
                     `{named}.method({})` for example, or write the operator into a trait of your own",
                    named
                )),
            );
            return Ty::Opaque;
        }
        if left == Ty::Opaque || right == Ty::Opaque {
            return Ty::Opaque;
        }
        // An operation leaning on a value whose type is still to be settled
        // leans the whole expression towards the arithmetic it spells.
        if left == Ty::Infer || right == Ty::Infer {
            if op.is_comparison() {
                return Ty::Bool;
            }
            return Ty::Infer;
        }
        if let Some(out) = self.operator_types(op, &left, &right, span) {
            return out;
        }
        let (left, right) = (left.adopt(&right), right.adopt(&left));
        let left = left.defaulted();
        let right = right.defaulted();
        if left == Ty::Str || right == Ty::Str {
            return self.string_binary(op, left, right, span);
        }
        if left.is_pointer() || right.is_pointer() {
            return self.pointer_binary(op, left, right, span);
        }
        if left == Ty::Unit || right == Ty::Unit {
            self.error(
                code::TYPE_MISMATCH,
                format!(
                    "there is no `{}` between `{}` and `{}`",
                    symbol(op),
                    left.name(),
                    right.name()
                ),
                span,
            );
            return Ty::Opaque;
        }
        if matches!(left, Ty::Struct(_) | Ty::Instance { .. } | Ty::Array(_))
            || matches!(right, Ty::Struct(_) | Ty::Instance { .. } | Ty::Array(_))
            || matches!(left, Ty::Enum { .. })
            || matches!(right, Ty::Enum { .. })
        {
            if !op.is_comparison() {
                self.error(
                    code::TYPE_MISMATCH,
                    format!(
                        "there is no `{}` between `{}` and `{}`",
                        symbol(op),
                        left.name(),
                        right.name()
                    ),
                    span,
                );
                return Ty::Opaque;
            }
            if left == right {
                return Ty::Bool;
            }
            self.mismatch(span, &left, &right);
            return Ty::Opaque;
        }
        if left == Ty::Bool && right == Ty::Bool && matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
            return Ty::Bool;
        }
        if op.is_bitwise() {
            return self.bitwise_types(op, left, right, span);
        }
        if !left.is_numeric() || !right.is_numeric() {
            let bad = if !left.is_numeric() { left } else { right };
            self.error(
                code::TYPE_MISMATCH,
                format!("there is no `{}` on `{}` values", symbol(op), bad.name()),
                span,
            );
            return Ty::Opaque;
        }
        if (left == Ty::Bool || right == Ty::Bool) && left != right {
            self.error(
                code::TYPE_MISMATCH,
                "`bool` values do not mix with numbers; write the comparison out",
                span,
            );
            return Ty::Opaque;
        }
        let common = self.common_type(&left, &right);
        if op.is_comparison() {
            return Ty::Bool;
        }
        if left == Ty::Bool || right == Ty::Bool {
            self.error(
                code::TYPE_MISMATCH,
                "there is no arithmetic on `bool` values",
                span,
            );
            return Ty::Opaque;
        }
        if op == BinaryOp::Mod && common.is_float() {
            return common;
        }
        common
    }

    /// The operator's trait, its method, whether the operands trade places,
    /// and whether the answer is turned over: how each spelled-out operator
    /// reaches a trait (`docs/overloading.md` §3). `&&` and `||` join
    /// conditions and answer to no trait.
    fn operator(op: BinaryOp) -> Option<(&'static str, &'static str, bool, bool)> {
        Some(match op {
            BinaryOp::Add => ("Add", "add", false, false),
            BinaryOp::Sub => ("Sub", "sub", false, false),
            BinaryOp::Mul => ("Mul", "mul", false, false),
            BinaryOp::Div => ("Div", "div", false, false),
            BinaryOp::Mod => ("Rem", "rem", false, false),
            BinaryOp::BitAnd => ("BitAnd", "bit_and", false, false),
            BinaryOp::BitOr => ("BitOr", "bit_or", false, false),
            BinaryOp::BitXor => ("BitXor", "bit_xor", false, false),
            BinaryOp::Shl => ("Shl", "shl", false, false),
            BinaryOp::Shr => ("Shr", "shr", false, false),
            BinaryOp::Eq => ("Eq", "same", false, false),
            BinaryOp::NotEq => ("Eq", "same", false, true),
            BinaryOp::Lt => ("Ord", "less", false, false),
            BinaryOp::Gt => ("Ord", "less", true, false),
            BinaryOp::Le => ("Ord", "less", true, true),
            BinaryOp::Ge => ("Ord", "less", false, true),
            BinaryOp::And | BinaryOp::Or => return None,
        })
    }

    /// The trait call an operator means, when the lattice does not answer and
    /// one of the operands is a type of the program's own. The left type
    /// chooses the `impl` and the right type its arguments, exactly as a call
    /// will: `Vec3 * f32` is the `impl Mul<f32, Out> for Vec3`, and nothing
    /// else answers. A type the lattice already answers — a number, a
    /// `string`, a pointer — never comes here.
    fn operator_types(&mut self, op: BinaryOp, left: &Ty, right: &Ty, span: Span) -> Option<Ty> {
        let (named, method, swap, _) = Self::operator(op)?;
        let (base, other) = if swap {
            (right.clone(), left.clone())
        } else {
            (left.clone(), right.clone())
        };
        self.operator_answer(named, method, &base, Some(&other), symbol(op), span)
    }

    /// The one `impl` an operator or unary operator means: named trait, left
    /// type, and the argument on the right (`None` for a unary one, which
    /// answers in `Self`). One `impl` answers through the arguments it gave
    /// its trait, or the operator is not answered and `E0401` says so.
    fn operator_answer(
        &mut self,
        spelled: &str,
        method: &str,
        base: &Ty,
        other: Option<&Ty>,
        symbol: &str,
        span: Span,
    ) -> Option<Ty> {
        if !matches!(base, Ty::Struct(_) | Ty::Instance { .. } | Ty::Enum { .. }) {
            return None;
        }
        let named = self.trait_written(spelled);
        if !self.traits.contains_key(&named) {
            return None;
        }
        let owner = impl_key(base)?;
        let short = spelled;
        let words = operator_words(
            symbol,
            &base.defaulted().name(),
            other.map(|ty| ty.defaulted().name()),
        );
        let mut answered: Vec<(String, Ty)> = Vec::new();
        let mut candidates = 0;
        for imp in self.impls.iter() {
            if !same_name(&imp.named, &named) || !same_name(&imp.owner, &owner) {
                continue;
            }
            candidates += 1;
            if imp.args.is_empty() {
                let same_kind = other.is_none()
                    || other
                        .and_then(impl_key)
                        .is_some_and(|key| same_name(&imp.owner, &key));
                if same_kind {
                    answered.push((
                        owner.clone(),
                        match method {
                            "same" | "less" => Ty::Bool,
                            _ => base.clone(),
                        },
                    ));
                }
            } else if let Some(other) = other {
                if imp.args.len() == 2 && operand_fits(&imp.args[0], other) {
                    answered.push((imp.args[0].name(), imp.args[1].clone()));
                }
            }
        }
        match answered.len() {
            0 => {}
            1 => return answered.pop().map(|(_, out)| out),
            _ => {
                let options = answered
                    .iter()
                    .map(|(right, _)| format!("`{right}`"))
                    .collect::<Vec<_>>()
                    .join(" and ");
                self.report(
                    span,
                    Diagnostic::error(
                        code::AMBIGUOUS_OPERATOR,
                        format!("this `{symbol}` on `{}` could mean {options}", base.name()),
                    )
                    .with_label("more than one `impl` answers for these types")
                    .with_note("an untyped literal is not enough to say which `impl` is meant")
                    .with_help(
                        "write the argument's type, or cast the literal to the type you mean",
                    ),
                );
                return Some(Ty::Opaque);
            }
        }
        // A sum type whose variants all ride alone — no payload anywhere —
        // is its tag, and a tag answers `==` without being asked twice: the
        // variants are the values, and the checker answers for them here so
        // a game of `match`es and `==`es does not owe a hand-written `impl`
        // per comparison. An `impl Eq` the program wrote answers first.
        if spelled == "Eq" && method == "same" {
            if let Ty::Enum { name, args } = base {
                let same_kind = other
                    .and_then(impl_key)
                    .is_some_and(|key| same_name(&owner, &key));
                if args.is_empty() && same_kind {
                    if let Some(shape) = self.enums.get(name) {
                        if shape.variants.iter().all(|(_, payload)| payload.is_empty()) {
                            return Some(Ty::Bool);
                        }
                    }
                }
            }
        }
        let short = named.rsplit('.').next().unwrap_or(short);
        if candidates > 0 {
            let right = other.map(Ty::name).unwrap_or_else(|| "nothing".to_string());
            self.report(
                span,
                Diagnostic::error(code::NO_OPERATOR_IMPL, words)
                    .with_label(format!("`{short}` answers other arguments for `{owner}`"))
                    .with_note(format!(
                        "an `impl {short} for {owner}` answering `{right}` answers this `{symbol}`"
                    )),
            );
        } else {
            self.report(
                span,
                Diagnostic::error(code::NO_OPERATOR_IMPL, words)
                    .with_note(format!(
                        "an implementation of `{short}` might be missing for `{owner}`"
                    ))
                    .with_help(format!(
                        "write `impl {short} for {owner}`, answering `{method}`"
                    )),
            );
        }
        Some(Ty::Opaque)
    }

    /// `&`, `|` and `^` join the bits of two whole numbers; `<<` and `>>` step
    /// one whole number by a count, so they keep the type of the value being
    /// stepped and never meet the two operands in a common type.
    fn bitwise_types(&mut self, op: BinaryOp, left: Ty, right: Ty, span: Span) -> Ty {
        if op.is_shift() {
            self.shift_count(right, span);
            if !left.is_integral() {
                return self.bitwise_on(op, &left, span);
            }
            return left;
        }
        if !left.is_integral() {
            return self.bitwise_on(op, &left, span);
        }
        if !right.is_integral() {
            return self.bitwise_on(op, &right, span);
        }
        self.common_type(&left, &right)
    }

    /// The count side of a shift: any whole number will do, and its width
    /// says nothing about the value being stepped.
    fn shift_count(&mut self, count: Ty, span: Span) {
        // A shift distance is a machine thing; a waiting literal standing as
        // one takes its default.
        self.settle_uses();
        if count.is_integral() {
            return;
        }
        self.error(
            code::TYPE_MISMATCH,
            format!(
                "a shift counts with a whole number, not a `{}`",
                count.name()
            ),
            span,
        );
    }

    /// A bitwise operator asked for the bits of something that has no bits to
    /// join. A `bool` gets pointed at the operator that joins conditions.
    fn bitwise_on(&mut self, op: BinaryOp, bad: &Ty, span: Span) -> Ty {
        let message = format!("there is no `{}` on `{}` values", symbol(op), bad.name());
        let mut error = Diagnostic::error(code::TYPE_MISMATCH, message);
        if *bad == Ty::Bool {
            let note = match op {
                BinaryOp::BitAnd => "`&&` joins two conditions",
                BinaryOp::BitOr => "`||` joins two conditions",
                _ => "a `bool` has no bits for this operator to join",
            };
            error = error.with_note(note);
        }
        self.report(span, error);
        Ty::Opaque
    }

    fn string_binary(&mut self, op: BinaryOp, left: Ty, right: Ty, span: Span) -> Ty {
        if op == BinaryOp::Add && left == Ty::Str && right == Ty::Str {
            return Ty::Str;
        }
        if op.is_comparison() && left == Ty::Str && right == Ty::Str {
            if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
                return Ty::Bool;
            }
            self.error(
                code::TYPE_MISMATCH,
                "`string` orders with `strings.less`, not with `<`",
                span,
            );
            return Ty::Opaque;
        }
        let mut diagnostic = Diagnostic::error(
            code::TYPE_MISMATCH,
            format!(
                "there is no `{}` between `{}` and `{}`",
                symbol(op),
                left.name(),
                right.name()
            ),
        )
        .with_label("these two values do not meet at this operator");
        if op == BinaryOp::Add {
            diagnostic = diagnostic
                .with_help("text is written with `$\"..\"`, and a number walks into it on its own");
        }
        self.report(span, diagnostic);
        Ty::Opaque
    }

    fn pointer_binary(&mut self, op: BinaryOp, left: Ty, right: Ty, span: Span) -> Ty {
        let numeric = |ty: &Ty| ty.is_integral() && *ty != Ty::Bool;
        let same_target = left == right || left == Ty::Ptr || right == Ty::Ptr;
        match op {
            BinaryOp::Add | BinaryOp::Sub
                if (left.is_pointer() && numeric(&right))
                    || (numeric(&left) && right.is_pointer()) =>
            {
                if !left.is_pointer() {
                    return right.clone();
                }
                left
            }
            BinaryOp::Eq | BinaryOp::NotEq if left.is_pointer() && right.is_pointer() => {
                if same_target {
                    Ty::Bool
                } else {
                    self.error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`{}` compares pointers to different things: `{}` and `{}`",
                            symbol(op),
                            left.name(),
                            right.name()
                        ),
                        span,
                    );
                    Ty::Opaque
                }
            }
            BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Ge
                if left.is_pointer() && right.is_pointer() =>
            {
                if same_target {
                    Ty::Bool
                } else {
                    self.error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`{}` compares pointers to different things: `{}` and `{}`",
                            symbol(op),
                            left.name(),
                            right.name()
                        ),
                        span,
                    );
                    Ty::Opaque
                }
            }
            _ => {
                self.error(
                    code::TYPE_MISMATCH,
                    format!(
                        "there is no `{}` between `{}` and `{}`",
                        symbol(op),
                        left.name(),
                        right.name()
                    ),
                    span,
                );
                Ty::Opaque
            }
        }
    }

    /// The same lattice the codegen uses: floats absorb ints at `f64`,
    /// mixed sign meets at the first width that holds both.
    fn common_type(&mut self, a: &Ty, b: &Ty) -> Ty {
        if a == b {
            return a.clone();
        }
        if a.is_float() || b.is_float() {
            if a.is_float() && b.is_float() {
                return if a.width() >= b.width() {
                    a.clone()
                } else {
                    b.clone()
                };
            }
            return Ty::F64;
        }
        if a.is_signed() == b.is_signed() {
            return if a.width() >= b.width() {
                a.clone()
            } else {
                b.clone()
            };
        }
        let (unsigned, signed) = if a.is_signed() { (b, a) } else { (a, b) };
        for width in [8u32, 16, 32, 64] {
            let candidate = if signed.is_signed() {
                match width {
                    8 => Ty::I8,
                    16 => Ty::I16,
                    32 => Ty::I32,
                    _ => Ty::I64,
                }
            } else {
                match width {
                    8 => Ty::U8,
                    16 => Ty::U16,
                    32 => Ty::U32,
                    _ => Ty::U64,
                }
            };
            if width > unsigned.width() && width >= signed.width() {
                return candidate;
            }
        }
        if a.width() >= b.width() {
            a.clone()
        } else {
            b.clone()
        }
    }

    fn unary(&mut self, op: UnaryOp, operand: &Expr, span: Span) -> Ty {
        match op {
            UnaryOp::Not => {
                let ty = self.infer(operand);
                if ty == Ty::Opaque {
                    return Ty::Opaque;
                }
                if ty != Ty::Bool {
                    let ty = ty.defaulted();
                    self.error(
                        code::NOT_BOOLEAN,
                        format!("`!` needs a `bool`, found `{}`", ty.name()),
                        span,
                    );
                    return Ty::Bool;
                }
                Ty::Bool
            }
            UnaryOp::Neg => {
                let ty = self.infer(operand);
                match ty {
                    Ty::IntConst(value) => Ty::IntConst(value.wrapping_neg()),
                    Ty::FloatConst(value) => Ty::FloatConst(-value),
                    Ty::Opaque => Ty::Opaque,
                    concrete => {
                        let concrete = concrete.defaulted();
                        if concrete.is_numeric() {
                            concrete
                        } else if let Some(out) =
                            self.operator_answer("Neg", "neg", &concrete, None, "-", span)
                        {
                            out
                        } else {
                            self.error(
                                code::TYPE_MISMATCH,
                                format!("`-` needs a number, found `{}`", concrete.name()),
                                span,
                            );
                            Ty::Opaque
                        }
                    }
                }
            }
            UnaryOp::BitNot => {
                let ty = self.infer(operand);
                match ty {
                    Ty::IntConst(value) => Ty::IntConst(!value),
                    Ty::Opaque => Ty::Opaque,
                    concrete => {
                        let concrete = concrete.defaulted();
                        if concrete.is_integral() {
                            concrete
                        } else if let Some(out) =
                            self.operator_answer("Not", "not", &concrete, None, "~", span)
                        {
                            out
                        } else {
                            self.error(
                                code::TYPE_MISMATCH,
                                format!("`~` needs a whole number, found `{}`", concrete.name()),
                                span,
                            );
                            Ty::Opaque
                        }
                    }
                }
            }
            UnaryOp::AddressOf => {
                // `&named_function` and `&module.named_function` are the
                // address of a function: the value has the shape the
                // function was written with, and nothing else about it.
                let written = match operand {
                    Expr::Ident { name, .. } => Some(name.clone()),
                    Expr::Path {
                        qualifier,
                        name,
                        args,
                        ..
                    } if args.is_empty() && !qualifier.is_empty() => {
                        Some(format!("{qualifier}.{name}"))
                    }
                    // `strings.less`: the name before the dot is a module
                    // when no local answers to it, and the one after is the
                    // function that lives there.
                    Expr::Field { base, name, .. } => match base.as_ref() {
                        Expr::Ident {
                            name: qualifier, ..
                        } if self.lookup(qualifier).is_none() => {
                            Some(format!("{qualifier}.{}", name.name))
                        }
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(written) = written {
                    let named =
                        self.at_home(&written, |spelling| self.functions.contains_key(spelling));
                    if self.functions.contains_key(named.as_str())
                        || self.filled.contains_key(named.as_str())
                    {
                        // A `fn` written where a value goes may leave its
                        // parameters unwritten: the value waits, quietly, for
                        // a slot or a call to say what they hold.
                        let program = self.program;
                        if program
                            .function_named(named.as_str())
                            .is_some_and(|declaration| left_unwritten(declaration))
                            && !self.filled.contains_key(named.as_str())
                        {
                            return Ty::Unwritten(named);
                        }
                        if let Some(shape) = self.shape_of(named.as_str()) {
                            return shape;
                        }
                    }
                }
                let stood = self.infer(operand);
                // An address is a place of some one width: a waiting literal
                // whose address is taken is a variable of its default width.
                self.settle_uses();
                let target = stood.defaulted();
                match target {
                    // `&arr` and `&arr[a..b]` both make a view; taking the
                    // address of a view is the same view, unchanged.
                    Ty::Array(element) | Ty::Slice(element) => Ty::Slice(element),
                    target => Ty::Targeted(Box::new(target)),
                }
            }
            UnaryOp::Load => {
                let value = self.infer(operand);
                match value {
                    Ty::Targeted(target) => *target,
                    Ty::Ptr => Ty::Opaque,
                    Ty::Opaque => Ty::Opaque,
                    concrete => {
                        self.error(
                            code::TYPE_MISMATCH,
                            format!("`*` needs a pointer, found `{}`", concrete.name()),
                            span,
                        );
                        Ty::Opaque
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ sum types

    /// The enum a value belongs to, when it belongs to one.
    fn sum_of<'t>(&self, ty: &'t Ty) -> Option<(&'t str, &'t [Ty])> {
        match ty {
            Ty::Enum { name, args } => Some((name, args)),
            _ => None,
        }
    }

    /// Which enum a name written without its enum belongs to. The prelude's two
    /// answer first; a program's own enum may own the name, and where more than
    /// one does the spelling is ambiguous, so nothing is claimed.
    fn owner_of_variant(&self, variant: &str) -> Option<String> {
        for name in ["Option", "Result"] {
            if let Some(shape) = self.enums.get(name) {
                if shape.has_variant(variant) {
                    return Some(name.to_string());
                }
            }
        }
        let owners: Vec<&String> = self
            .enums
            .iter()
            .filter(|(_, shape)| shape.has_variant(variant))
            .map(|(name, _)| name)
            .collect();
        match owners.as_slice() {
            [one] => Some((*one).clone()),
            _ => None,
        }
    }

    /// A variant named with no parentheses and no fields: `Shape::Empty`,
    /// `ParseError::OutOfRange`, `None`. A payload-carrying variant spelled this
    /// way is a call missing its argument, which is worth one diagnostic.
    fn nullary_variant_of(
        &mut self,
        owner: &str,
        variant: &str,
        span: Span,
        expected: Option<&Ty>,
    ) -> Ty {
        let Some(shape) = self.enums.get(owner).cloned() else {
            return Ty::Opaque;
        };
        let Some((_, payload)) = shape.variant(variant) else {
            return Ty::Opaque;
        };
        if !payload.is_empty() {
            self.error(
                code::TYPE_MISMATCH,
                format!("`{owner}::{variant}` needs its payload: write `{owner}::{variant}(..)`"),
                span,
            );
            return Ty::Opaque;
        }
        self.enum_value(&shape, expected)
    }

    /// The same, where the enum is not written: `None`, or a bare `Active`.
    fn nullary_variant(&mut self, name: &str, span: Span, expected: Option<&Ty>) -> Ty {
        let Some(owner) = self.owner_of_variant(name) else {
            return Ty::Opaque;
        };
        self.nullary_variant_of(&owner, name, span, expected)
    }

    /// The instantiation a sum-type value takes: the one the surrounding
    /// program asks for, or parameters the checker has no way to know yet. With
    /// none of them known the value is left unknown too, which is how a `None`
    /// beside a C pointer stays quiet (DESIGN 2). A raw pointer is a position a
    /// `None` can fill with its null, and that is what it fills.
    fn enum_value(&self, shape: &Shape, expected: Option<&Ty>) -> Ty {
        match expected {
            Some(Ty::Enum { name, args }) if name == &shape.name && shape.takes(args.len()) => {
                Ty::Enum {
                    name: shape.name.clone(),
                    args: args.clone(),
                }
            }
            Some(Ty::Ptr) => Ty::Ptr,
            _ => {
                if shape.params.is_empty() {
                    return Ty::Enum {
                        name: shape.name.clone(),
                        args: Vec::new(),
                    };
                }
                Ty::Opaque
            }
        }
    }

    /// `Shape::Circle(2.0)`, `Some(3)`, `Err(ParseError::OutOfRange)`.
    fn constructor(
        &mut self,
        owner: &str,
        variant: &str,
        args: &[Expr],
        span: Span,
        expected: Option<&Ty>,
    ) -> Ty {
        let Some(shape) = self.enums.get(owner).cloned() else {
            return Ty::Opaque;
        };
        // A variant hands out a value. A payload is a type, which no argument
        // can be named for, and a payload written with fields is written with
        // braces around those fields rather than with a name in front of each.
        if let Some((_, payload)) = shape.variant(variant) {
            let written = format!("{owner}::{variant}");
            let complaints = match payload {
                Payload::Named(fields) => {
                    let stood = fields
                        .iter()
                        .map(|(name, _)| format!("{name}: .."))
                        .collect::<Vec<_>>()
                        .join(", ");
                    args.iter()
                        .filter_map(|arg| match arg {
                            Expr::NamedArg { name, .. } => Some(
                                Diagnostic::error(
                                    code::ARGUMENT_NAME,
                                    format!("`{written}` was written with fields, not parameters"),
                                )
                                .with_span(name.span)
                                .with_label("a field is written inside braces")
                                .with_help(format!("`{written} {{ {stood} }}`")),
                            ),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                }
                _ => nothing_to_name(&written, args),
            };
            for complaint in complaints {
                self.diagnostics.push(complaint);
            }
        }
        let Some((_, payload)) = shape.variant(variant).map(|(i, p)| (i, p.clone())) else {
            let names: Vec<&str> = shape
                .variants
                .iter()
                .map(|(name, _)| name.as_str())
                .collect();
            let mut diagnostic = Diagnostic::error(
                code::UNDECLARED,
                format!("no variant `{variant}` found for `{owner}`"),
            )
            .with_label("not a variant of this enum");
            if let Some(meant) = similar_name(variant, names.iter().copied()) {
                diagnostic = diagnostic.with_help(format!(
                    "a variant of `{owner}` that looks like `{variant}`: `{owner}::{meant}`"
                ));
            } else {
                diagnostic = diagnostic.with_note(format!(
                    "the variants of `{owner}` are {}",
                    names
                        .iter()
                        .map(|name| format!("{owner}::{name}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            self.report(span, diagnostic);
            for argument in args {
                let _ = self.infer(argument);
            }
            return Ty::Opaque;
        };
        let written = payload_arity(&payload);
        if written != args.len() {
            let carried = self.payload_of(&shape, &Vec::new(), &payload);
            let named = carried
                .iter()
                .map(|ty| ty.name())
                .collect::<Vec<_>>()
                .join(", ");
            let mut diagnostic = Diagnostic::error(
                code::WRONG_ARITY,
                format!(
                    "`{owner}::{variant}` takes {}, but {} {} supplied",
                    dux_diag::counted(written, "payload"),
                    dux_diag::counted(args.len(), "argument"),
                    if args.len() == 1 { "was" } else { "were" }
                ),
            )
            .with_label(if args.len() > written {
                "this payload is more than the variant carries"
            } else {
                "this payload is not the whole of it"
            });
            diagnostic = match (written, args.len()) {
                (0, _) => diagnostic.with_help(format!(
                    "`{owner}::{variant}` carries nothing: write it on its own"
                )),
                (1, 0) => diagnostic.with_help(format!(
                    "give it the one payload it asks for: `{variant}(..)`"
                )),
                (1, _) => {
                    diagnostic.with_help(format!("leave all but one payload out: `{variant}(..)`"))
                }
                _ => diagnostic.with_help(format!(
                    "give it exactly {}, one for each type it carries",
                    dux_diag::counted(written, "payload")
                )),
            };
            if !named.is_empty() {
                diagnostic =
                    diagnostic.with_note(format!("`{owner}::{variant}` carries `{named}`"));
            }
            self.report(span, diagnostic);
            for argument in args {
                let _ = self.infer(argument);
            }
            return self.enum_value(&shape, expected);
        }
        let inferred: Vec<Ty> = args
            .iter()
            .map(|argument| {
                let seen = self.infer(argument);
                self.settle_uses();
                seen.defaulted()
            })
            .collect();
        let instantiation = self.instantiation(&shape, &payload, &inferred, expected);
        let resolved = self.payload_of(&shape, &instantiation, &payload);
        for (argument, want) in args.iter().zip(resolved) {
            self.expect(argument, &want);
        }
        Ty::Enum {
            name: shape.name.clone(),
            args: instantiation,
        }
    }

    /// Which parameters an instantiation uses. The context decides when it has
    /// a say; otherwise a parameter is whatever the payload written for it is.
    fn instantiation(
        &self,
        shape: &Shape,
        payload: &Payload,
        inferred: &[Ty],
        expected: Option<&Ty>,
    ) -> Vec<Ty> {
        if let Some(Ty::Enum { name, args }) = expected {
            if name == &shape.name && shape.takes(args.len()) {
                return args.clone();
            }
        }
        let written: Vec<&Type> = match payload {
            Payload::Empty => Vec::new(),
            Payload::Tuple(types) => types.iter().collect(),
            Payload::Named(fields) => fields.iter().map(|(_, ty)| ty).collect(),
        };
        let mut known: Vec<(String, Ty)> = Vec::new();
        for (spelled, got) in written.iter().zip(inferred) {
            if let Type::Named { name, args, .. } = spelled {
                if args.is_empty()
                    && shape.params.iter().any(|param| param == name)
                    && !known.iter().any(|(known, _)| known == name)
                {
                    known.push((name.clone(), got.clone()));
                }
            }
        }
        shape
            .params
            .iter()
            .map(|param| {
                known
                    .iter()
                    .find(|(known, _)| known == param)
                    .map(|(_, ty)| ty.clone())
                    .unwrap_or(Ty::Opaque)
            })
            .collect()
    }

    /// `Shape::Rect { w: 3.0, h: 4.0 }`: a variant whose payload is named, made
    /// field by field. Every field the payload declares has to be written.
    fn named_constructor(
        &mut self,
        owner: &str,
        written: &str,
        fields: &[(dux_ast::Ident, Expr)],
        span: Span,
        expected: Option<&Ty>,
    ) -> Ty {
        let Some(shape) = self.enums.get(owner).cloned() else {
            return Ty::Opaque;
        };
        let variant = variant_of_name(written);
        let Some(payload) = shape.variant(variant).map(|(_, payload)| payload.clone()) else {
            return Ty::Opaque;
        };
        if !matches!(payload, Payload::Named(_)) && !payload.is_empty() {
            self.error(
                code::TYPE_MISMATCH,
                format!("`{written}` takes its payload by position: write `{written}(..)`"),
                span,
            );
        }
        let declared = self.payload_fields(&shape, &self.made_of(&shape, expected), &payload);
        for (field, value) in fields {
            match declared.iter().find(|(known, _)| known == &field.name) {
                Some((_, ty)) => {
                    self.expect(value, ty);
                }
                None => {
                    let _ = self.infer(value);
                    self.missing_field(written, &field.name, field.span);
                }
            }
        }
        let left: Vec<&String> = declared
            .iter()
            .filter(|(known, _)| !fields.iter().any(|(field, _)| field.name == *known))
            .map(|(known, _)| known)
            .collect();
        if !left.is_empty() {
            self.report(
                span,
                Diagnostic::error(
                    code::TYPE_MISMATCH,
                    format!(
                        "missing {}: `{written}` also wants {}",
                        if left.len() == 1 { "field" } else { "fields" },
                        left.iter()
                            .map(|field| format!("`{field}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
                .with_label("the payload is only partly written")
                .with_help("a sum-type value writes every field of its payload"),
            );
        }
        self.enum_value(&shape, expected)
    }

    /// The arguments an enum is made of where nothing says otherwise: its own
    /// parameters, standing in for whatever the checker is not told.
    fn made_of(&self, shape: &Shape, expected: Option<&Ty>) -> Vec<Ty> {
        match expected {
            Some(Ty::Enum { name, args }) if name == &shape.name && shape.takes(args.len()) => {
                args.clone()
            }
            _ => shape.params.iter().map(|_| Ty::Opaque).collect(),
        }
    }

    /// A variant's payload with the enum's parameters replaced by an
    /// instantiation's arguments.
    fn payload_of(&self, shape: &Shape, args: &[Ty], payload: &Payload) -> Vec<Ty> {
        let bindings: Vec<(String, Ty)> = shape
            .params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        match payload {
            Payload::Empty => Vec::new(),
            Payload::Tuple(types) => types
                .iter()
                .map(|ty| self.resolve_type_in(ty, 1, &bindings))
                .collect(),
            Payload::Named(fields) => fields
                .iter()
                .map(|(_, ty)| self.resolve_type_in(ty, 1, &bindings))
                .collect(),
        }
    }

    /// The fields a struct-payload variant declares, resolved the same way.
    fn payload_fields(&self, shape: &Shape, args: &[Ty], payload: &Payload) -> Vec<(String, Ty)> {
        let bindings: Vec<(String, Ty)> = shape
            .params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        match payload {
            Payload::Named(fields) => fields
                .iter()
                .map(|(name, ty)| (name.clone(), self.resolve_type_in(ty, 1, &bindings)))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// What the arms of a `match` on this type have to cover.
    fn coverage(&self, subject: &Ty) -> Coverage {
        match subject {
            Ty::Opaque => Coverage::plain(false),
            Ty::Bool => Coverage {
                declared: vec![("true".to_string(), false), ("false".to_string(), false)],
                ..Coverage::plain(true)
            },
            Ty::Enum { name, args } if self.enums.contains_key(name) => Coverage {
                enum_name: Some(name.clone()),
                args: args.clone(),
                ..Coverage::plain(true)
            },
            _ => Coverage::plain(true),
        }
    }

    /// The values of `owner<args>` that `reach` does not touch, spelled the way
    /// a pattern spells them: `Shape::Rect { .. }` at the top, `Some(None)` one
    /// level in. A level the checker cannot name has no holes to report, and
    /// neither has one that every arm reaches.
    fn holes(&self, owner: &str, args: &[Ty], reach: &Cover, outer: bool) -> Vec<String> {
        let Cover::Parts(list) = reach else {
            return Vec::new();
        };
        let Some(shape) = self.enums.get(owner) else {
            return Vec::new();
        };
        let subject = Ty::Enum {
            name: owner.to_string(),
            args: args.to_vec(),
        };
        let prefix = if outer {
            format!("{owner}::")
        } else {
            String::new()
        };
        let mut holes = Vec::new();
        for (variant, _) in &shape.variants {
            let Some((_, inside)) = list.iter().find(|(name, _)| name == variant) else {
                holes.push(self.variant_reached(shape, args, variant, &prefix));
                continue;
            };
            holes.extend(self.payload_holes(&subject, variant, inside, &prefix));
        }
        holes
    }

    /// The things a variant carries, in the order its declaration lists them,
    /// named when the declaration gave them names.
    fn payload_slots(&self, subject: &Ty, variant: &str) -> Vec<(Option<String>, Ty)> {
        let Some((owner, args)) = self.sum_of(subject) else {
            return Vec::new();
        };
        let Some(shape) = self.enums.get(owner) else {
            return Vec::new();
        };
        let Some((_, payload)) = shape.variant(variant_of_name(variant)) else {
            return Vec::new();
        };
        if matches!(payload, Payload::Named(_)) {
            return self
                .payload_fields(shape, args, payload)
                .into_iter()
                .map(|(name, ty)| (Some(name), ty))
                .collect();
        }
        self.payload_of(shape, args, payload)
            .into_iter()
            .map(|ty| (None, ty))
            .collect()
    }

    /// How far the patterns written inside a variant reach into what it
    /// carries. A thing no pattern was written for is left to a wildcard,
    /// which reaches all of it.
    fn reached_inside(&self, slots: &[(Option<String>, Ty)], given: &[Option<&Pattern>]) -> Cover {
        let reach = slots
            .iter()
            .zip(given)
            .map(|((_, ty), written)| match written {
                Some(pattern) => self.cover_of(pattern, ty),
                None => Cover::Whole,
            })
            .collect();
        Cover::of_slots(reach)
    }

    /// The values a variant holds that its patterns leave out, spelled as the
    /// pattern that would reach them: `Num(_)` for a variant one arm tested
    /// against a number, `Pair(Color::Green, _)` for a variant whose first
    /// field one arm matched against one colour of several.
    fn payload_holes(
        &self,
        subject: &Ty,
        variant: &str,
        inside: &Cover,
        prefix: &str,
    ) -> Vec<String> {
        let slots = self.payload_slots(subject, variant);
        if slots.is_empty() {
            return if inside.is_whole() {
                Vec::new()
            } else {
                vec![format!("{prefix}{variant}")]
            };
        }
        let arms: &[Cover] = match inside {
            Cover::Arms(arms) => arms,
            other => std::slice::from_ref(other),
        };
        let reaches: Vec<Vec<Cover>> = arms
            .iter()
            .map(|arm| match arm {
                Cover::Slots(reach) => (0..slots.len())
                    .map(|index| reach.get(index).cloned().unwrap_or(Cover::Whole))
                    .collect(),
                other => vec![(*other).clone(); slots.len()],
            })
            .collect();
        if reaches.iter().any(|arm| arm.iter().all(Cover::is_whole)) {
            return Vec::new();
        }
        // Arms that each test one and the same thing the variant carries add
        // together. Arms that test different things, or several at once, leave
        // the checker with a cross product of values, and it does not walk one.
        let mut tested = None;
        let mut together = vec![Cover::Nothing; slots.len()];
        for arm in &reaches {
            let Some(index) = arm.iter().position(|reach| !reach.is_whole()) else {
                continue;
            };
            let alone = arm
                .iter()
                .enumerate()
                .all(|(other, reach)| other == index || reach.is_whole());
            let same = tested.is_none_or(|seen| seen == index);
            if !alone || !same {
                // Arms that test several of the things at once, or one thing
                // in one arm and a different thing in the next, leave the
                // checker with a combination of values, and it does not walk
                // one. Saying nothing beats saying something untrue.
                return Vec::new();
            }
            tested = Some(index);
            together[index] = together[index].clone().joined(arm[index].clone());
        }
        let Some(index) = tested else {
            return Vec::new();
        };
        self.value_holes(&slots[index].1, &together[index])
            .into_iter()
            .map(|hole| filled(variant, &slots, prefix, index, &hole))
            .collect()
    }

    /// The values of one thing a variant carries that its patterns leave out.
    fn value_holes(&self, ty: &Ty, reach: &Cover) -> Vec<String> {
        if reach.is_whole() {
            return Vec::new();
        }
        match (ty, reach) {
            // A `bool` has two values and both are spelled in the language.
            (Ty::Bool, Cover::Parts(list)) => ["true", "false"]
                .iter()
                .filter(|value| !list.iter().any(|(name, _)| name == *value))
                .map(|value| value.to_string())
                .collect(),
            (Ty::Enum { name, args }, Cover::Parts(_)) => self.holes(name, args, reach, false),
            // A number, a range, a string: the checker has no list of the
            // values left, only the knowing that some are.
            _ => vec!["_".to_string()],
        }
    }

    /// The pattern that reaches a variant and everything it can hold, which is
    /// what an arm has to say to close it: `Shape::Point` for a variant that
    /// carries nothing, `Shape::Circle(_)` for one that carries a thing, and
    /// `Shape::Rect { .. }` for one that carries named fields.
    fn variant_reached(&self, shape: &Shape, args: &[Ty], variant: &str, prefix: &str) -> String {
        let Some((_, payload)) = shape.variant(variant) else {
            return format!("{prefix}{variant}");
        };
        if matches!(payload, Payload::Named(_)) {
            return format!("{prefix}{variant} {{ .. }}");
        }
        let held = self.payload_of(shape, args, payload);
        if held.is_empty() {
            return format!("{prefix}{variant}");
        }
        let blanks = vec!["_"; held.len()];
        format!("{prefix}{variant}({})", blanks.join(", "))
    }

    fn cover_of(&self, pattern: &Pattern, subject: &Ty) -> Cover {
        match pattern {
            Pattern::Literal { value, .. } => match &**value {
                Expr::Bool { value, .. } => {
                    Cover::one(if *value { "true" } else { "false" }, Cover::Whole)
                }
                // A literal reaches one value of what a variant carries, and
                // the checker cannot name the rest of them.
                _ => Cover::Some,
            },
            Pattern::Range { .. } => Cover::Some,
            Pattern::Or { alternatives, .. } => alternatives
                .iter()
                .map(|one| self.cover_of(one, subject))
                .fold(Cover::Nothing, Cover::joined),
            Pattern::Wildcard { .. } | Pattern::Else { .. } | Pattern::Error { .. } => Cover::Whole,
            Pattern::Name { name, .. } => match self.enum_variant_of(subject, &name.name) {
                Some(_) => Cover::one(&name.name, Cover::Whole),
                None => Cover::Whole,
            },
            Pattern::Path { name, .. } => Cover::one(name, Cover::Whole),
            Pattern::Tuple { name, elements, .. } => {
                let slots = self.payload_slots(subject, name);
                let given: Vec<Option<&Pattern>> =
                    (0..slots.len()).map(|index| elements.get(index)).collect();
                Cover::one(name, self.reached_inside(&slots, &given))
            }
            Pattern::Struct { name, fields, .. } => {
                let slots = self.payload_slots(subject, name);
                let given: Vec<Option<&Pattern>> = slots
                    .iter()
                    .map(|(field, _)| {
                        fields.iter().find_map(|written| match written {
                            FieldPattern::Nested {
                                name: key, pattern, ..
                            } if Some(&key.name) == field.as_ref() => Some(&**pattern),
                            _ => None,
                        })
                    })
                    .collect();
                Cover::one(name, self.reached_inside(&slots, &given))
            }
        }
    }

    /// Check a pattern against the value it will be matched against, binding
    /// the names it introduces. The answer says whether the pattern refutes
    /// nothing: a wildcard, an `else`, a name that binds the whole value.
    fn pattern(&mut self, pattern: &Pattern, subject: &Ty) -> bool {
        match pattern {
            Pattern::Wildcard { .. } | Pattern::Else { .. } | Pattern::Error { .. } => true,
            Pattern::Literal { value, span } => {
                let spelled = self.infer(value);
                self.coerce(spelled, subject, *span);
                false
            }
            Pattern::Range { start, end, .. } => {
                for bound in [start, end] {
                    match &**bound {
                        Pattern::Literal { value, span } => {
                            let spelled = self.infer(value);
                            self.coerce(spelled, subject, *span);
                        }
                        other => {
                            let _ = self.pattern(other, subject);
                        }
                    }
                }
                false
            }
            Pattern::Or { alternatives, .. } => {
                let mut covers = false;
                for alternative in alternatives {
                    covers |= self.pattern(alternative, subject);
                }
                covers
            }
            Pattern::Name { name, span } => match self.enum_variant_of(subject, &name.name) {
                Some(true) => false,
                Some(false) => {
                    self.error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`{}` carries a payload: write `{}(..)` to take it apart",
                            name.name, name.name
                        ),
                        *span,
                    );
                    false
                }
                None => {
                    self.define(&name.name, subject.clone(), false);
                    true
                }
            },
            Pattern::Path {
                qualifier,
                name,
                span,
            } => {
                let Some((_, _, payload)) =
                    self.variant_of_pattern(Some(qualifier), name, subject, *span)
                else {
                    return false;
                };
                if !payload.is_empty() {
                    self.error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`{qualifier}::{name}` carries a payload: write `{qualifier}::{name}(..)`",
                        ),
                        *span,
                    );
                }
                false
            }
            Pattern::Tuple {
                qualifier,
                name,
                elements,
                span,
            } => {
                let resolved = self.variant_of_pattern(qualifier.as_deref(), name, subject, *span);
                let want = match &resolved {
                    Some((shape, args, payload)) => self.payload_of(shape, args, payload),
                    None => elements.iter().map(|_| Ty::Opaque).collect(),
                };
                if resolved.is_some() && want.len() != elements.len() {
                    let named = want
                        .iter()
                        .map(|ty| ty.name())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let mut diagnostic = Diagnostic::error(
                        code::WRONG_ARITY,
                        format!(
                            "`{name}` carries {}, the pattern gives {}",
                            dux_diag::counted(want.len(), "value"),
                            elements.len()
                        ),
                    )
                    .with_span(*span)
                    .with_label("this pattern does not match what the variant carries");
                    if !named.is_empty() {
                        diagnostic = diagnostic.with_note(format!("`{name}` carries `{named}`"));
                    }
                    let letters = ["a", "b", "c", "d", "e", "f"];
                    let bound = (0..want.len())
                        .map(|slot| letters[slot.min(letters.len() - 1)])
                        .collect::<Vec<_>>()
                        .join(", ");
                    diagnostic = diagnostic.with_help(format!(
                        "name one binding for each value: `{name}({bound})`"
                    ));
                    self.report(*span, diagnostic);
                }
                for (element, want) in elements.iter().zip(want) {
                    let _ = self.pattern(element, &want);
                }
                false
            }
            Pattern::Struct {
                qualifier,
                name,
                fields,
                rest,
                span,
            } => {
                let resolved = self.variant_of_pattern(qualifier.as_deref(), name, subject, *span);
                let declared = match &resolved {
                    Some((shape, args, payload)) => {
                        if matches!(payload, Payload::Tuple(_)) && !payload.is_empty() {
                            self.error(
                                code::TYPE_MISMATCH,
                                format!(
                                    "`{name}` carries its payload by position: write `{name}(..)`",
                                ),
                                *span,
                            );
                        }
                        self.payload_fields(shape, args, payload)
                    }
                    None => Vec::new(),
                };
                for field in fields {
                    match field {
                        FieldPattern::Shorthand { name: field, span } => {
                            match declared.iter().find(|(known, _)| known == &field.name) {
                                Some((_, ty)) => self.define(&field.name, ty.clone(), false),
                                None => {
                                    if resolved.is_some() {
                                        self.error(
                                            code::TYPE_MISMATCH,
                                            format!("`{name}` has no field `{}`", field.name),
                                            *span,
                                        );
                                    }
                                    self.define(&field.name, Ty::Opaque, false);
                                }
                            }
                        }
                        FieldPattern::Nested {
                            name: field,
                            pattern,
                            ..
                        } => {
                            let want = declared
                                .iter()
                                .find(|(known, _)| known == &field.name)
                                .map(|(_, ty)| ty.clone())
                                .unwrap_or(Ty::Opaque);
                            if want == Ty::Opaque && resolved.is_some() {
                                self.error(
                                    code::TYPE_MISMATCH,
                                    format!("`{name}` has no field `{}`", field.name),
                                    field.span,
                                );
                            }
                            let _ = self.pattern(pattern, &want);
                        }
                    }
                }
                if !rest {
                    let missing: Vec<&String> = declared
                        .iter()
                        .filter(|(known, _)| {
                            !fields.iter().any(|field| match field {
                                FieldPattern::Shorthand { name, .. }
                                | FieldPattern::Nested { name, .. } => name.name == *known,
                            })
                        })
                        .map(|(known, _)| known)
                        .collect();
                    if !missing.is_empty() {
                        self.report(
                            *span,
                            Diagnostic::error(
                                code::TYPE_MISMATCH,
                                format!(
                                    "missing {}: `{name}` also wants {}",
                                    if missing.len() == 1 {
                                        "field"
                                    } else {
                                        "fields"
                                    },
                                    missing
                                        .iter()
                                        .map(|field| format!("`{field}`"))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                ),
                            )
                            .with_label("the pattern is only partly written")
                            .with_help("write every field, or `..` to leave the rest alone"),
                        );
                    }
                }
                false
            }
        }
    }

    /// Is a bare name a variant of the enum being matched? `Some(true)` says it
    /// is and carries nothing, so the pattern matches without binding.
    fn enum_variant_of(&self, subject: &Ty, name: &str) -> Option<bool> {
        let (owner, _) = self.sum_of(subject)?;
        let shape = self.enums.get(owner)?;
        shape.variant(name).map(|(_, payload)| payload.is_empty())
    }

    /// Resolve a variant written in a pattern against the type being matched.
    /// `None` means the pattern is already reported, or the subject is a value
    /// the checker cannot name — and a pattern over an unknown still binds.
    fn variant_of_pattern(
        &mut self,
        owner: Option<&str>,
        variant: &str,
        subject: &Ty,
        span: Span,
    ) -> Option<(Shape, Vec<Ty>, Payload)> {
        let owner = match owner {
            Some(owner) => self.at_home(owner, |named| self.enums.contains_key(named)),
            None => match self.owner_of_variant(variant) {
                Some(owner) => owner,
                None => {
                    self.error(
                        code::UNDECLARED,
                        format!("`{variant}` is not a variant of anything in scope"),
                        span,
                    );
                    return None;
                }
            },
        };
        let Some(shape) = self.enums.get(&owner).cloned() else {
            self.error(
                code::TYPE_MISMATCH,
                format!("`{owner}` is not a sum type, so `{owner}::{variant}` matches nothing"),
                span,
            );
            return None;
        };
        let Some(payload) = shape.variant(variant).map(|(_, payload)| payload.clone()) else {
            let names: Vec<&str> = shape
                .variants
                .iter()
                .map(|(name, _)| name.as_str())
                .collect();
            let mut diagnostic = Diagnostic::error(
                code::UNDECLARED,
                format!("no variant `{variant}` found for `{owner}`"),
            )
            .with_label("not a variant of this enum");
            if let Some(meant) = similar_name(variant, names.iter().copied()) {
                diagnostic = diagnostic.with_help(format!(
                    "a variant of `{owner}` that looks like `{variant}`: `{owner}::{meant}`"
                ));
            } else {
                diagnostic = diagnostic.with_note(format!(
                    "the variants of `{owner}` are {}",
                    names
                        .iter()
                        .map(|name| format!("{owner}::{name}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            self.report(span, diagnostic);
            return None;
        };
        if !matches!(subject, Ty::Opaque) {
            let (named, args) = match self.sum_of(subject) {
                Some((named, args)) => (named.to_string(), args.to_vec()),
                None => {
                    self.error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`{owner}::{variant}` cannot match a value of type `{}`",
                            subject.name()
                        ),
                        span,
                    );
                    return None;
                }
            };
            if named != owner {
                self.error(
                    code::TYPE_MISMATCH,
                    format!("this arm is a `{owner}`, the `match` is on a `{named}`"),
                    span,
                );
                return None;
            }
            return Some((shape, args, payload));
        }
        Some((
            shape.clone(),
            shape.params.iter().map(|_| Ty::Opaque).collect(),
            payload,
        ))
    }

    // ---------------------------------------------------------- expressions

    /// Infer the type of `expr` with no particular expectation.
    fn infer(&mut self, expr: &Expr) -> Ty {
        self.typed(expr, None)
    }

    /// Infer `expr` in a position that demands `expected`, checking the fit.
    fn expect(&mut self, expr: &Expr, expected: &Ty) -> Ty {
        if expected.is_quiet() {
            let _ = self.infer(expr);
            return Ty::Opaque;
        }
        let got = self.typed(expr, Some(expected));
        self.coerce(got, expected, expr.span())
    }

    fn typed(&mut self, expr: &Expr, expected: Option<&Ty>) -> Ty {
        match expr {
            Expr::Int { value, .. } => {
                let value = *value as i128;
                match expected {
                    Some(to) if to.is_integral() && to.fits(value) => to.clone(),
                    Some(Ty::Opaque) => Ty::Opaque,
                    _ => Ty::IntConst(value),
                }
            }
            Expr::Float { value, .. } => match expected {
                Some(Ty::F32) => Ty::F32,
                Some(Ty::Opaque) => Ty::Opaque,
                _ => Ty::FloatConst(*value),
            },
            Expr::Bool { .. } => Ty::Bool,
            Expr::Char { value, .. } => match expected {
                Some(to) if (to.is_integral() || *to == Ty::Bool) && to.fits(*value as i128) => {
                    to.clone()
                }
                Some(Ty::Opaque) => Ty::Opaque,
                _ => Ty::IntConst(*value as i128),
            },
            Expr::Str { kind, .. } => match kind {
                // A C string literal is an address the program wrote down:
                // in a slot that names a pointer, it takes that pointer's
                // shape, exactly as an integer literal takes a `c_int`.
                dux_ast::StrKind::CString(_) => match expected {
                    Some(want) if want.is_pointer() || option_of_pointer(want) => want.clone(),
                    _ => Ty::Ptr,
                },
                _ => Ty::Str,
            },
            Expr::Ident { name, span } => {
                let found = self
                    .lookup(name)
                    .map(|context| (context.ty.clone(), context.pending));
                match found {
                    // A name standing on a waiting literal says its width is
                    // unwritten and leaves the answering to wherever the
                    // value lands.
                    Some((_, Some(cell))) => match self.settled_of(cell) {
                        Some(settled) => settled,
                        None => {
                            self.pending_use.push(cell);
                            self.holds_of(cell)
                        }
                    },
                    Some((ty, None)) => ty,
                    None => self.nullary_variant(name, *span, expected),
                }
            }
            Expr::Paren { inner, .. } => self.typed(inner, expected),
            // The name is matched where the callee's parameters are known;
            // what the checker measures is the value written after it.
            Expr::NamedArg { value, .. } => self.typed(value, expected),
            Expr::Unary { op, operand, span } => self.unary(*op, operand, *span),
            Expr::Binary { op, lhs, rhs, span } => {
                let _ = expected;
                self.binary(*op, lhs, rhs, *span)
            }
            Expr::Cast { value, target, .. } => {
                let _ = self.infer(value);
                self.resolve_type(target)
            }
            // A type names nothing to read: only `make` and `makes` take one,
            // and they answer with the memory they reserved.
            Expr::TypeLit { ty, span } => {
                let _ = self.resolve_type(ty);
                self.error(
                    code::TYPE_MISMATCH,
                    "a type is only welcome after `make` or `makes`",
                    *span,
                );
                Ty::Opaque
            }
            Expr::Call { callee, args, span } => self.call(callee, args, *span, expected),
            Expr::Field { base, name, .. } => {
                if let Some(shared) = self.global_of(base, &name.name) {
                    return shared;
                }
                let base = self.infer(base);
                self.field_type(&base, &name.name, name.span)
            }
            Expr::Index { base, index, span } => {
                let base = self.infer(base);
                // `[a..b]` is subslicing: it widens nothing and shortens nothing,
                // it makes a view over the same elements.
                if matches!(&**index, Expr::Range { .. }) {
                    for bound in range_bounds(index) {
                        let _ = self.infer(bound);
                    }
                    return match &base {
                        Ty::Array(element) => Ty::Slice(element.clone()),
                        Ty::Slice(element) => Ty::Slice(element.clone()),
                        Ty::Str => Ty::Str,
                        Ty::Opaque | Ty::Ptr => Ty::Opaque,
                        other => {
                            self.error(
                                code::TYPE_MISMATCH,
                                format!("there is no subslicing of `{}`", other.name()),
                                *span,
                            );
                            Ty::Opaque
                        }
                    };
                }
                let index = self.infer(index);
                match &base {
                    Ty::Array(element) => {
                        self.check_index(&index, *span);
                        (**element).clone()
                    }
                    Ty::Slice(element) => {
                        self.check_index(&index, *span);
                        (**element).clone()
                    }
                    Ty::Str => {
                        self.check_index(&index, *span);
                        Ty::U8
                    }
                    Ty::Opaque | Ty::Ptr => Ty::Opaque,
                    Ty::Targeted(target) => {
                        self.check_index(&index, *span);
                        (**target).clone()
                    }
                    _ => {
                        self.error(
                            code::TYPE_MISMATCH,
                            format!("there is no indexing on `{}`", base.name()),
                            *span,
                        );
                        Ty::Opaque
                    }
                }
            }
            Expr::Range { start, end, .. } => {
                for bound in start.iter().chain(end.iter()) {
                    let _ = self.infer(bound);
                }
                Ty::Opaque
            }
            Expr::Member { base, index, span } => {
                let base_ty = self.infer(base);
                match base_ty {
                    Ty::Tuple(elements) => match elements.get(*index as usize) {
                        Some(element) => element.clone(),
                        None => {
                            let count = elements.len();
                            let name = Ty::Tuple(elements).name();
                            let members: Vec<String> =
                                (0..count).map(|at| format!("`.{at}`")).collect();
                            let members = if members.is_empty() {
                                "nothing".to_string()
                            } else {
                                members.join(", ")
                            };
                            self.report(
                                *span,
                                Diagnostic::error(
                                    code::TYPE_MISMATCH,
                                    format!("`{name}` has no member `.{index}`"),
                                )
                                .with_label(format!("this tuple has {members}"))
                                .with_help(format!("reach one of {members}")),
                            );
                            Ty::Opaque
                        }
                    },
                    Ty::Opaque => Ty::Opaque,
                    other => {
                        self.report(
                            *span,
                            Diagnostic::error(
                                code::TYPE_MISMATCH,
                                format!("`{}` has no member `.{index}`", other.name()),
                            )
                            .with_label(format!("a `{}` is not reached by position", other.name()))
                            .with_help("only a tuple is reached by position: `(a.0, a.1)`"),
                        );
                        Ty::Opaque
                    }
                }
            }
            Expr::Tuple { elements, .. } if elements.is_empty() => Ty::Unit,
            Expr::Tuple { elements, span } => {
                let wanted: Vec<Option<Ty>> = match expected {
                    Some(Ty::Tuple(parts)) if parts.len() == elements.len() => {
                        parts.iter().map(|part| Some(part.clone())).collect()
                    }
                    _ => vec![None; elements.len()],
                };
                let parts: Vec<Ty> = elements
                    .iter()
                    .zip(wanted)
                    .map(|(element, want)| self.typed(element, want.as_ref()).defaulted())
                    .collect();
                let _ = span;
                Ty::Tuple(parts)
            }
            Expr::Try { operand, span } => {
                let inner = self.infer(operand);
                self.propagates(inner, *span)
            }
            Expr::Chain { source, rest, span } => self.through_chain(source, rest, *span),
            Expr::Held { .. } => self.chains.last().cloned().unwrap_or(Ty::Opaque),
            Expr::Coalesce {
                held,
                otherwise,
                span,
            } => self.coalesces(held, otherwise, *span),
            Expr::ArrayLiteral { elements, span } => self.array_literal(elements, *span, expected),
            Expr::RepeatedArray { value, len, span } => {
                let _ = self.infer(len);
                let element = match expected {
                    Some(Ty::Array(inner)) => {
                        let inner = (**inner).clone();
                        self.expect(value, &inner)
                    }
                    _ => self.infer(value),
                };
                let _ = span;
                Ty::Array(Box::new(element.defaulted()))
            }
            Expr::Path {
                qualifier,
                name,
                args,
                span,
            } => {
                for arg in args {
                    let _ = self.resolve_type(arg);
                }
                self.nullary_variant_of(qualifier, name, *span, expected)
            }
            Expr::StructLiteral {
                name,
                args,
                fields,
                span,
            } => {
                let name = self.at_home(name, |named| {
                    self.structs.contains_key(named) || self.generic_structs.contains_key(named)
                });
                let name = name.as_str();
                if !self.structs.contains_key(name) {
                    if let Some(record) = self.generic_structs.get(name).cloned() {
                        return self
                            .generic_record_value(name, &record, args, fields, *span, expected);
                    }
                    if let Some(owner) = self.owner_of_variant(variant_of_name(name)) {
                        return self.named_constructor(&owner, name, fields, *span, expected);
                    }
                }
                for arg in args {
                    let _ = self.resolve_type(arg);
                }
                let declared = self.structs.get(name).cloned();
                for (field, value) in fields {
                    match &declared {
                        Some(fields) => match fields.iter().find(|(known, _)| known == &field.name)
                        {
                            Some((_, ty)) => {
                                let ty = self.resolve_field(name, ty);
                                self.expect(value, &ty);
                            }
                            None => {
                                let _ = self.infer(value);
                                self.missing_field(name, &field.name, field.span);
                            }
                        },
                        None => {
                            let _ = self.infer(value);
                        }
                    }
                }
                if let Some(declared) = declared {
                    self.fields_written(name, fields, &declared, *span);
                }
                match self.structs.contains_key(name) {
                    true => Ty::Struct(name.to_string()),
                    false => Ty::Opaque,
                }
            }
            Expr::InterpString { parts, .. } => {
                for part in parts {
                    if let dux_ast::InterpolationPart::Hole {
                        written: Some(expression),
                        ..
                    } = part
                    {
                        let _ = self.infer(expression);
                    }
                }
                Ty::Str
            }
            Expr::CondBinding { pattern, value, .. } => {
                let subject = self.infer(value);
                self.scopes.push(Vec::new());
                let _ = self.pattern(pattern, &subject);
                self.scopes.pop();
                Ty::Bool
            }
            Expr::Match {
                subject,
                arms,
                span,
            } => {
                let subject = self.infer(subject);
                self.settle_uses();
                self.arms(arms, &subject, expected, *span)
            }
            Expr::If {
                cond,
                then_arm,
                else_arm,
                span,
            } => {
                let bound = self.condition(cond);
                let then_ty = self.expression_in(then_arm, expected);
                if bound {
                    self.scopes.pop();
                }
                match else_arm {
                    Some(other) => {
                        let else_ty = self.expression_in(other, expected);
                        self.unify(then_ty, else_ty, *span)
                    }
                    None => Ty::Unit,
                }
            }
            Expr::Block { block, value, .. } => {
                self.value_block(block, value);
                self.typed(value, expected)
            }
            // A closure is normally a declaration by now: one that stands
            // here is a capture the lift has told about. Its body is read
            // with its parameters bound and its answer in hand, so nothing
            // new is complained beyond what the capture already said.
            Expr::FnLit {
                params,
                return_ty,
                body,
                ..
            } => {
                let answer = match return_ty {
                    Some(ty) => self.resolve_type(ty),
                    None => Ty::Unit,
                };
                let saved = std::mem::replace(&mut self.result, answer);
                self.scopes.push(Vec::new());
                for parameter in params {
                    let ty = self.resolve_type(&parameter.ty);
                    self.define(&parameter.name.name, ty, false);
                }
                for statement in &body.stmts {
                    self.statement(statement);
                }
                self.scopes.pop();
                self.result = saved;
                Ty::Opaque
            }
            Expr::Error { .. } => Ty::Opaque,
        }
    }

    fn expression_in(&mut self, expr: &Expr, expected: Option<&Ty>) -> Ty {
        match expected {
            Some(to) => self.expect(expr, to),
            None => self.infer(expr),
        }
    }

    fn check_index(&mut self, index: &Ty, span: Span) {
        if *index == Ty::Opaque {
            return;
        }
        let index = index.defaulted();
        if !index.is_integral() {
            self.error(
                code::TYPE_MISMATCH,
                format!("indexing needs an integer, found `{}`", index.name()),
                span,
            );
        }
    }

    fn array_literal(&mut self, elements: &[Expr], span: Span, expected: Option<&Ty>) -> Ty {
        let element = match expected {
            Some(Ty::Array(inner)) | Some(Ty::Slice(inner)) => Some((**inner).clone()),
            _ => None,
        };
        let mut known: Option<Ty> = element.clone();
        for element_expr in elements {
            match &known {
                Some(to) => {
                    self.expect(element_expr, to);
                }
                None => {
                    let first = self.infer(element_expr);
                    let first = match expected {
                        Some(expected) => self.coerce(first, expected, element_expr.span()),
                        None => first.defaulted(),
                    };
                    if !matches!(first, Ty::Opaque) {
                        known = Some(first);
                    }
                }
            }
        }
        let _ = span;
        Ty::Array(Box::new(known.unwrap_or(Ty::Opaque)))
    }

    /// The type of `base.field`. A field of a declared `struct` that does not
    /// exist is reported; anything the checker does not know the shape of
    /// stays silent.
    fn field_type(&mut self, base: &Ty, field: &str, span: Span) -> Ty {
        if let Ty::Targeted(target) = base {
            return self.field_type(target, field, span);
        }
        if let Ty::Instance { name, args } = base {
            let record = self.generic_structs.get(name).cloned();
            if let Some(record) = record {
                let declared = record
                    .fields
                    .iter()
                    .find(|(known, _)| known == field)
                    .map(|(_, ty)| ty.clone());
                if let Some(declared) = declared {
                    let saved = std::mem::take(&mut self.instantiation);
                    self.instantiation = record
                        .params
                        .iter()
                        .cloned()
                        .zip(args.iter().cloned())
                        .collect();
                    let ty = self.resolve_field(name, &declared);
                    self.instantiation = saved;
                    return ty;
                }
                self.missing_field(name, field, span);
            }
            return Ty::Opaque;
        }
        if let Ty::Struct(name) = base {
            let declared = self.structs.get(name).and_then(|fields| {
                fields
                    .iter()
                    .find(|(known, _)| known == field)
                    .map(|(_, ty)| ty.clone())
            });
            if let Some(declared) = declared {
                return self.resolve_field(name, &declared);
            }
            if self.structs.contains_key(name) {
                self.missing_field(name, field, span);
            }
        }
        Ty::Opaque
    }

    /// A record value writes every field the record declares. A field left
    /// out is not a default waiting to be filled: the value would carry
    /// nothing where the program means to read something.
    /// A record value writes every field the record declares, unless the
    /// field was written with a default — then leaving it out is how the
    /// default is asked for. A field with neither is the one that cannot be.
    fn fields_written(
        &mut self,
        owner: &str,
        fields: &[(dux_ast::Ident, dux_ast::Expr)],
        declared: &[(String, Type)],
        span: Span,
    ) {
        let defaults = self.record_defaults.get(owner);
        let left: Vec<String> = declared
            .iter()
            .filter(|(known, _)| !fields.iter().any(|(written, _)| &written.name == known))
            .filter(|(known, _)| {
                !defaults.is_some_and(|has| has.iter().any(|field| field == known))
            })
            .map(|(known, _)| known.clone())
            .collect();
        if left.is_empty() {
            return;
        }
        let every = declared
            .iter()
            .filter(|(known, _)| {
                !fields.iter().any(|(written, _)| &written.name == known)
                    && !defaults.is_some_and(|has| has.iter().any(|field| field == known))
            })
            .map(|(known, _)| format!("{known}: .."))
            .collect::<Vec<_>>()
            .join(", ");
        let list = match left.len() {
            1 => format!("the field `{}`", left[0]),
            _ => format!(
                "the fields {}",
                left.iter()
                    .map(|field| format!("`{field}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        self.report(
            span,
            Diagnostic::error(
                code::MISSING_FIELD,
                format!("`{owner}` is written without {list}"),
            )
            .with_label("this record value leaves a field out")
            .with_help(format!(
                "write every field `{owner}` declares: `{owner} {{ {every} }}`"
            )),
        );
    }

    fn missing_field(&mut self, owner: &str, field: &str, span: Span) {
        let mut known: Vec<&str> = match self.structs.get(owner) {
            Some(fields) => fields.iter().map(|(known, _)| known.as_str()).collect(),
            None => self
                .generic_structs
                .get(owner)
                .map(|record| {
                    record
                        .fields
                        .iter()
                        .map(|(known, _)| known.as_str())
                        .collect()
                })
                .unwrap_or_default(),
        };
        known.sort_unstable();
        let mut diagnostic = Diagnostic::error(
            code::TYPE_MISMATCH,
            format!("`{owner}` has no field `{field}`"),
        )
        .with_label("unknown field");
        if let Some(meant) = similar_name(field, known.iter().copied()) {
            diagnostic = diagnostic.with_help(format!(
                "`{owner}` has a field that looks like `{field}`: `{meant}`"
            ));
        } else if !known.is_empty() {
            diagnostic =
                diagnostic.with_help(format!("`{owner}` writes the fields {}", known.join(", ")));
        }
        self.report(span, diagnostic);
    }

    /// A method call that reached a type with no such method. The names the
    /// type does answer are close enough to show, because a misspelling is
    /// what this usually is.
    fn missing_method(&mut self, owner: &str, method: &str) -> Diagnostic {
        let mut known: Vec<&str> = self
            .methods
            .keys()
            .chain(self.generic_methods.keys())
            .filter(|(held, _)| held == owner)
            .map(|(_, held)| held.as_str())
            .collect();
        known.sort_unstable();
        known.dedup();
        let mut diagnostic = Diagnostic::error(
            code::UNDECLARED,
            format!("no method `{method}` found for `{owner}`"),
        )
        .with_label("this type has no method of that name");
        if let Some(meant) = similar_name(method, known.iter().copied()) {
            diagnostic = diagnostic.with_help(format!(
                "`{owner}` has a method that looks like `{method}`: `{meant}`"
            ));
        } else {
            diagnostic = diagnostic.with_note(format!(
                "methods are declared in an `impl {owner}` block, or in a trait that `impl {owner}` answers"
            ));
        }
        diagnostic
    }

    /// `make(T)` and `makes(T, n)` name a type, not a value: the first
    /// argument must be a type, `make` takes nothing else and `makes` one
    /// length, and what `makes` counts must be counted in numbers.
    fn allocation_call(&mut self, name: &str, args: &[Expr], span: Span) -> Ty {
        let wants = if name == "make" { 1 } else { 2 };
        if args.len() != wants {
            self.report(
                span,
                Diagnostic::error(
                    code::WRONG_ARITY,
                    if name == "make" {
                        "`make` wants exactly one type: what to allocate".to_string()
                    } else {
                        "`makes` wants a type and a length: what to allocate and how many"
                            .to_string()
                    },
                ),
            );
        }
        let element = match args.first() {
            Some(Expr::Ident { name, span }) => {
                let written = Type::Named {
                    name: name.clone(),
                    args: Vec::new(),
                    span: *span,
                };
                // A name that resolves to nothing is a parameter the body
                // was written under — the resolver is the pass that decides
                // whether a name means anything at all.
                self.resolve_type(&written)
            }
            Some(Expr::TypeLit { ty, .. }) => self.resolve_type(ty),
            Some(argument) => {
                self.report(
                    argument.span(),
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!("`{name}` wants a type to allocate, and this is a value"),
                    ),
                );
                let _ = self.infer(argument);
                return Ty::Opaque;
            }
            None => {
                self.report(
                    span,
                    Diagnostic::error(
                        code::WRONG_ARITY,
                        format!("`{name}` wants a type to allocate"),
                    ),
                );
                return Ty::Opaque;
            }
        };
        if name == "makes" {
            if args.len() != 2 {
                for argument in args.iter().skip(1) {
                    let _ = self.infer(argument);
                }
                return Ty::Slice(Box::new(element));
            }
            let length = self.infer(&args[1]);
            if !matches!(
                length,
                Ty::I8
                    | Ty::I16
                    | Ty::I32
                    | Ty::I64
                    | Ty::U8
                    | Ty::U16
                    | Ty::U32
                    | Ty::U64
                    | Ty::IntConst(_)
                    | Ty::C(_)
            ) {
                self.report(
                    args[1].span(),
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`makes` counts elements, and `{}` is not a number",
                            length.name()
                        ),
                    ),
                );
            }
            return Ty::Slice(Box::new(element));
        }
        Ty::Targeted(Box::new(element))
    }

    /// `free` gives back one owner — the pointer `make` answered with, the
    /// run `makes` answered with, or the bytes a text operation built; a
    /// program that hands it something else, or more than one thing, hears
    /// about it before anything runs.
    fn release_call(&mut self, name: &str, args: &[Expr], span: Span) -> Ty {
        if args.len() != 1 {
            self.report(
                span,
                Diagnostic::error(
                    code::WRONG_ARITY,
                    format!(
                        "`{name}` takes one owner, and this hands over {}",
                        args.len()
                    ),
                ),
            );
            for argument in args {
                let _ = self.infer(argument);
            }
            return Ty::Unit;
        }
        let held = self.infer(&args[0]);
        // A type the checker could not work out — across a module boundary,
        // most likely — is no licence to complain: the release is refused
        // where the types are known and kept quiet where they are not.
        let fits = matches!(
            held,
            Ty::Ptr | Ty::Targeted(_) | Ty::Slice(_) | Ty::Str | Ty::Opaque
        );
        if !fits {
            self.report(
                args[0].span(),
                Diagnostic::error(
                    code::TYPE_MISMATCH,
                    format!(
                        "`free` gives back what `make`, `makes` or a text operation allocated, and `{}` holds none",
                        held.name()
                    ),
                ),
            );
        }
        Ty::Unit
    }

    fn call(&mut self, callee: &Expr, args: &[Expr], span: Span, expected: Option<&Ty>) -> Ty {
        let name = match callee {
            Expr::Ident { name, .. } => Some(name.clone()),
            Expr::Paren { inner, .. } => match inner.as_ref() {
                Expr::Ident { name, .. } => Some(name.clone()),
                _ => None,
            },
            _ => None,
        };
        if let Some(name) = &name {
            // `make(T)` and `makes(T, n)` name a type, not a value, so their
            // result is known without checking the first argument.
            if matches!(name.as_str(), "make" | "makes") && !self.functions.contains_key(name) {
                return self.allocation_call(name, args, span);
            }
            if name == "free" && !self.functions.contains_key(name) {
                return self.release_call(name, args, span);
            }
            let named = self.at_home(name, |spelling| {
                self.functions.contains_key(spelling)
                    || self.generic_functions.contains_key(spelling)
            });
            if named != *name {
                if let Some(generic) = self.generic_functions.get(named.as_str()).cloned() {
                    return self.generic_call(&named, &generic, &[], args, span);
                }
                if let Some(signature) = self.functions.get(named.as_str()).cloned() {
                    return self.call_signature(&signature, args, span);
                }
            }
            if !self.functions.contains_key(name) {
                if let Some(result) = builtin_result(name) {
                    for complaint in nothing_to_name(name, args) {
                        self.diagnostics.push(complaint);
                    }
                    for arg in args {
                        let _ = self.infer(arg);
                    }
                    return result;
                }
            }
            // `Some(3)` and `Err(e)` are spelled without their enum, which is
            // how a predeclared sum type is meant to read.
            if !self.functions.contains_key(name) {
                if let Some(owner) = self.owner_of_variant(name) {
                    return self.constructor(&owner, name, args, span, expected);
                }
            }
            if let Some(generic) = self.generic_functions.get(name.as_str()).cloned() {
                return self.generic_call(name, &generic, &[], args, span);
            }
            if let Some(signature) = self.functions.get(name).cloned() {
                return self.call_signature(&signature, args, span);
            }
        }
        // The type arguments a path carries are read where the path itself is
        // checked, so a call says nothing about them and nothing is said twice.
        if let Expr::Path {
            qualifier,
            name,
            args: written,
            ..
        } = callee
        {
            if qualifier.is_empty() {
                if let Some(generic) = self.generic_functions.get(name.as_str()).cloned() {
                    return self.generic_call(name, &generic, written, args, span);
                }
            }
            if self.enums.contains_key(qualifier) {
                return self.constructor(qualifier, name, args, span, expected);
            }
            // `math.sqrt(x)`: a name written through the module it lives in.
            if !qualifier.is_empty() {
                let named = format!("{qualifier}.{name}");
                if let Some(generic) = self.generic_functions.get(named.as_str()).cloned() {
                    return self.generic_call(&named, &generic, written, args, span);
                }
                if let Some(signature) = self.functions.get(named.as_str()).cloned() {
                    return self.call_signature(&signature, args, span);
                }
            }
        }
        if let Expr::Field { base, name, .. } = callee {
            // `List<i32>.new()`: a method of a generic `impl` called on the
            // type, which says what the `impl`'s parameters stand for.
            if let Expr::Path {
                qualifier,
                name: type_name,
                args: written,
                ..
            } = base.as_ref()
            {
                if qualifier.is_empty() && !written.is_empty() {
                    let spelled = Type::Named {
                        name: type_name.clone(),
                        args: written.clone(),
                        span,
                    };
                    let base = self.resolve_type(&spelled);
                    let key = (type_name.clone(), name.name.clone());
                    if let Some(generic) = self.generic_methods.get(&key).cloned() {
                        return self.generic_method(&base, &key, &generic, args, span);
                    }
                }
                // `math.Mat4.identity()`: a static read through the module the
                // record lives in. The record's name carries its module, so
                // the method is the same pair a call at home would find.
                if !qualifier.is_empty() && written.is_empty() {
                    let owner = format!("{qualifier}.{type_name}");
                    if self.structs.contains_key(&owner)
                        || self.generic_structs.contains_key(&owner)
                    {
                        let key = (owner.clone(), name.name.clone());
                        if let Some(generic) = self.generic_methods.get(&key).cloned() {
                            let stood = if generic.params.is_empty() {
                                Ty::Struct(owner.clone())
                            } else {
                                Ty::Opaque
                            };
                            return self.generic_method(&stood, &key, &generic, args, span);
                        }
                        if let Some(signature) = self.methods.get(&key).cloned() {
                            return self.call_signature(&signature, args, span);
                        }
                    }
                }
            }
            // `math.Mat4.identity()`: the walk off the dots names a module
            // and then the record that lives in it, and the name after that
            // is one of the record's statics.
            if let Expr::Field {
                base: inner,
                name: type_name,
                ..
            } = base.as_ref()
            {
                if let Expr::Ident { name: module, .. } = inner.as_ref() {
                    if self.lookup(module).is_none() {
                        let owner = format!("{module}.{}", type_name.name);
                        if self.structs.contains_key(&owner)
                            || self.generic_structs.contains_key(&owner)
                        {
                            let key = (owner.clone(), name.name.clone());
                            if let Some(generic) = self.generic_methods.get(&key).cloned() {
                                let stood = if generic.params.is_empty() {
                                    Ty::Struct(owner.clone())
                                } else {
                                    Ty::Opaque
                                };
                                return self.generic_method(&stood, &key, &generic, args, span);
                            }
                            if let Some(signature) = self.methods.get(&key).cloned() {
                                return self.call_signature(&signature, args, span);
                            }
                        }
                    }
                }
            }
            // `math.sqrt(x)`: what walks off the dot is a module, not a value,
            // and a module's members are known by where they live.
            if let Expr::Ident {
                name: qualifier, ..
            } = base.as_ref()
            {
                if self.lookup(qualifier).is_none() {
                    let named = format!("{qualifier}.{}", name.name);
                    if let Some(generic) = self.generic_functions.get(named.as_str()).cloned() {
                        return self.generic_call(&named, &generic, &[], args, span);
                    }
                    if let Some(signature) = self.functions.get(named.as_str()).cloned() {
                        return self.call_signature(&signature, args, span);
                    }
                    if let Some(outcome) = self.spelled_out(qualifier, &name.name, args, name.span)
                    {
                        return outcome;
                    }
                    // The name before the dot answers to a module, so the
                    // complaint belongs to the name after it: the module is
                    // there and the member is not.
                    if self.module_has_a_name(qualifier) {
                        self.missing_from_module(qualifier, &name.name, name.span);
                        for argument in args {
                            let _ = self.infer(argument);
                        }
                        return Ty::Opaque;
                    }
                }
                // `V.zero()` written from the module that declares `V`. The
                // name before the dot is a record and the method lives under
                // where the record lives, so the bare name has to be read at
                // home before it is taken for a value that isn't there.
                if self.lookup(qualifier).is_none() {
                    let owner = self.at_home(qualifier, |spelling| {
                        self.structs.contains_key(spelling)
                            || self.generic_structs.contains_key(spelling)
                    });
                    let known = self.structs.contains_key(&owner)
                        || self.generic_structs.contains_key(&owner);
                    if known {
                        let key = (owner.clone(), name.name.clone());
                        if let Some(generic) = self.generic_methods.get(&key).cloned() {
                            let stood = if generic.params.is_empty() {
                                Ty::Struct(owner.clone())
                            } else {
                                Ty::Opaque
                            };
                            return self.generic_method(&stood, &key, &generic, args, span);
                        }
                        if let Some(signature) = self.methods.get(&key).cloned() {
                            return self.call_signature(&signature, args, span);
                        }
                    }
                }
            }
            let base = self.infer(base);
            if name.name == "len" && args.is_empty() {
                match &base {
                    Ty::Array(_) | Ty::Slice(_) | Ty::Str => return Ty::U64,
                    _ => {}
                }
            }
            // `xs.data()` is the view's address: a `*T` for a `[]T`.
            if name.name == "data" && args.is_empty() {
                if let Ty::Slice(element) = &base {
                    return Ty::Targeted(element.clone());
                }
            }
            // `p.offset(n)` is `p + n`; the target travels with it.
            if name.name == "offset" && args.len() == 1 {
                match &base {
                    Ty::Targeted(target) => {
                        let _ = self.infer(&args[0]);
                        return Ty::Targeted(target.clone());
                    }
                    Ty::Ptr => {
                        let _ = self.infer(&args[0]);
                        return Ty::Ptr;
                    }
                    _ => {}
                }
            }
            // A `string` is a view over bytes already: `.bytes()` says what it
            // is a view of.
            if name.name == "bytes" && args.is_empty() && matches!(&base, Ty::Str) {
                return Ty::Slice(Box::new(Ty::U8));
            }
            // `.runes()` decodes the UTF-8 into code points: a view over
            // `rune`, and `rune` is an `i32` by another name.
            if name.name == "runes" && args.is_empty() && matches!(&base, Ty::Str) {
                return Ty::Slice(Box::new(Ty::I32));
            }
            // A bounded parameter has the methods its bounds name, and no
            // others: which `impl` will answer is not known yet, but which
            // trait does is, and that is enough to check the call.
            if base.param().is_some() {
                return self.within_bounds(&base, &name.name, args, name.span);
            }
            // A sum type is a type an `impl` may extend too, and its arguments
            // say what the `impl`'s parameters stand for. A sum type with no
            // method of that name is the program's mistake: nothing below this
            // point can build the call, and answering `Opaque` here used to hand
            // codegen a call with no function behind it, which compiled, linked
            // and then hung at run time with no diagnostic anywhere.
            if let Ty::Enum { name: owner, .. } = &base {
                let key = (owner.clone(), name.name.clone());
                if let Some(generic) = self.generic_methods.get(&key).cloned() {
                    return self.generic_method(&base, &key, &generic, args, span);
                }
                if let Some(signature) = self.methods.get(&key).cloned() {
                    return self.call_signature(&signature, args, span);
                }
                if let Some(outcome) = self.reached(&base, &name.name, args, name.span) {
                    return outcome;
                }
                for argument in args {
                    let _ = self.infer(argument);
                }
                let missing = self.missing_method(owner, &name.name);
                self.report(name.span, missing);
                return Ty::Opaque;
            }
            if let Some(owner) = base.record_owner() {
                let key = (owner.clone(), name.name.clone());
                if let Some(generic) = self.generic_methods.get(&key).cloned() {
                    return self.generic_method(&base, &key, &generic, args, span);
                }
                if let Some(signature) = self
                    .methods
                    .get(&(owner.clone(), name.name.clone()))
                    .cloned()
                {
                    let Signature {
                        params,
                        required,
                        spelled,
                        ..
                    } = &signature;
                    if signature.check_arguments
                        && (args.len() < *required || args.len() > params.len())
                    {
                        let room = if *required == params.len() {
                            format!("takes {}", dux_diag::counted(params.len(), "argument"))
                        } else if args.len() > params.len() {
                            format!(
                                "takes at most {}",
                                dux_diag::counted(params.len(), "argument")
                            )
                        } else {
                            format!(
                                "needs {}, and takes at most {}",
                                dux_diag::counted(*required, "argument"),
                                dux_diag::counted(params.len(), "argument")
                            )
                        };
                        let mut arity = Diagnostic::error(
                            code::WRONG_ARITY,
                            format!(
                                "`{owner}.{}` {room}, but {} {} supplied",
                                name.name,
                                dux_diag::counted(args.len(), "argument"),
                                if args.len() == 1 { "was" } else { "were" }
                            ),
                        )
                        .with_label("a method's receiver is written before the dot, not inside it");
                        if args.len() > params.len() {
                            arity = arity.with_help(format!(
                                "leave the extra arguments out: `{}` takes {}",
                                spelled,
                                dux_diag::counted(params.len(), "argument")
                            ));
                        } else {
                            arity = arity.with_help(format!(
                                "give `{}` the {} it takes",
                                spelled,
                                dux_diag::counted(*required, "argument")
                            ));
                        }
                        self.report(name.span, arity);
                        for argument in args {
                            let _ = self.infer(argument);
                        }
                        return signature.result;
                    }
                    return self.call_signature(&signature, args, span);
                }
                let holds_the_name = self
                    .structs
                    .get(owner)
                    .is_some_and(|fields| fields.iter().any(|(known, _)| *known == name.name));
                if holds_the_name {
                    for argument in args {
                        let _ = self.infer(argument);
                    }
                    return Ty::Opaque;
                }
                if let Some(outcome) = self.reached(&base, &name.name, args, name.span) {
                    return outcome;
                }
                let missing = self.missing_method(owner, &name.name);
                self.report(name.span, missing);
                return Ty::Opaque;
            }
            // A primitive is a type an `impl` may extend like any other:
            // `impl Ord for i32` is how `<` arrives for the numbers, written
            // where the numbers are.
            if let Some(outcome) = self.reached(&base, &name.name, args, name.span) {
                return outcome;
            }
            // A method on a type the checker does not model yet (a string
            // view, a slice, `rawptr`) belongs to the standard library and is
            // silent until the milestone that owns it arrives.
            let _ = span;
            return Ty::Opaque;
        }
        for complaint in no_names_written(args) {
            self.diagnostics.push(complaint);
        }
        let stood = self.infer(callee);
        // A `fn` written without its types, called before any slot answered
        // them: what the call hands it says what they hold.
        if let Ty::Unwritten(named) = &stood {
            let mut given = Vec::new();
            for argument in args {
                let seen = self.infer(argument);
                self.settle_uses();
                given.push(seen.defaulted());
            }
            let asked = Ty::Function {
                params: given,
                result: Box::new(Ty::Infer),
            };
            self.fill_written_function(named, &asked, span);
            // What the call answers with is what the function answers with:
            // read the function now, so the answer arrives where it is used.
            self.ensure_read(named);
            if let Some(Ty::Function { params, result }) = self.shape_of(named) {
                if params.len() == args.len() {
                    for (argument, asked) in args.iter().zip(&params) {
                        self.expect(argument, asked);
                    }
                }
                return *result;
            }
            return Ty::Infer;
        }
        if let Ty::Function { params, result } = stood {
            if params.len() != args.len() {
                self.report(
                    span,
                    Diagnostic::error(
                        code::WRONG_ARITY,
                        format!(
                            "a `fn` value taking {} is called with {}",
                            dux_diag::counted(params.len(), "argument"),
                            dux_diag::counted(args.len(), "argument"),
                        ),
                    )
                    .with_note(format!(
                        "the value is a `{}`",
                        Ty::Function { params, result }.name()
                    )),
                );
                for arg in args {
                    let _ = self.infer(arg);
                }
                return Ty::Opaque;
            }
            for (argument, asked) in args.iter().zip(params.iter()) {
                self.expect(argument, asked);
            }
            return *result;
        }
        for arg in args {
            let _ = self.infer(arg);
        }
        Ty::Opaque
    }

    /// A method of a generic `impl`, at the receiver that called for it. The
    /// receiver says what the parameters are, and the signature the call sees
    /// is the one that was written with those answers put in their place.
    fn generic_method(
        &mut self,
        base: &Ty,
        key: &(String, String),
        generic: &GenericMethod,
        args: &[Expr],
        span: Span,
    ) -> Ty {
        // The receiver may arrive as a value or as a pointer to one; either
        // way it is a record and it says what the parameters are.
        let seen = base.target().unwrap_or(base);
        let Some((_, given)) = seen.record() else {
            for argument in args {
                let _ = self.infer(argument);
            }
            return Ty::Opaque;
        };
        if given.len() != generic.params.len() {
            return Ty::Opaque;
        }
        let saved_receiver = self.receiver.replace(seen.clone());
        let saved = std::mem::take(&mut self.instantiation);
        self.instantiation = generic
            .params
            .iter()
            .zip(given)
            .map(|(param, given)| (param.clone(), given.clone()))
            .collect();
        // A method that says parameters of its own asks the call's arguments
        // to answer them, the way a generic `fn` does.
        if !generic.method_params.is_empty() {
            let mut answered_by = Vec::new();
            for (param, argument) in generic.declared.iter().zip(args) {
                let seen = self.infer(argument);
                self.fill(&generic.method_params, &param.ty, &seen, &mut answered_by);
            }
            let missing: Vec<String> = generic
                .method_params
                .iter()
                .filter(|name| !answered_by.iter().any(|(known, _)| known == *name))
                .cloned()
                .collect();
            if !missing.is_empty() {
                self.report(
                    span,
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!(
                            "this call cannot say what {} stands for",
                            missing
                                .iter()
                                .map(|name| format!("`{name}`"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    )
                    .with_note("write an argument the method can read the parameter from"),
                );
            }
            self.instantiation.extend(answered_by);
        }
        let answered = self.bounds_answered(&generic.bounds, span);
        // The instantiation spelled out: the receiver's types with the type's
        // name and the method's own types with the method's, which is how the
        // function the call asks for is named.
        let mut asked = key.0.clone();
        if !generic.params.is_empty() {
            let said = self.instantiation[..generic.params.len()]
                .iter()
                .map(|(_, ty)| ty.name())
                .collect::<Vec<_>>()
                .join(", ");
            asked = format!("{asked}<{said}>");
        }
        asked = format!("{asked}.{}", key.1);
        if !generic.method_params.is_empty() {
            let said = self.instantiation[generic.params.len()..]
                .iter()
                .map(|(_, ty)| ty.name())
                .collect::<Vec<_>>()
                .join(", ");
            asked = format!("{asked}<{said}>");
        }
        let mut params = Vec::new();
        let mut names = Vec::new();
        for param in &generic.declared {
            params.push(self.resolve_type(&param.ty));
            names.push(param.name.name.clone());
        }
        let result = generic
            .result
            .as_ref()
            .map(|ty| self.resolve_type(ty))
            .unwrap_or(Ty::Unit);
        let outcome = self.call_signature(
            &Signature {
                required: params.len(),
                params,
                names,
                spelled: key.1.clone(),
                result: result.clone(),
                check_arguments: true,
                external: false,
            },
            args,
            span,
        );
        // The body reads the receiver by name, so the reading of it starts
        // with the receiver bound, as `function` does.
        let mut read = Vec::new();
        if let Some(receiver) = &generic.receiver {
            read.push(receiver.clone());
        }
        read.extend(generic.declared.iter().cloned());
        if answered {
            self.read_body(
                &read,
                &result,
                &generic.body,
                &asked,
                &format!("{}.{}", key.0, key.1),
                span,
            );
        }
        self.instantiation = saved;
        self.receiver = saved_receiver;
        outcome
    }

    /// Whether the written name is a module the program reached: some
    /// declaration lives under it.
    fn module_has_a_name(&self, qualifier: &str) -> bool {
        let door = format!("{qualifier}.");
        self.functions.keys().any(|name| name.starts_with(&door))
            || self
                .generic_functions
                .keys()
                .any(|name| name.starts_with(&door))
    }

    /// How many of a module's members are worth naming when one is missing.
    const CLOSEST_SAID: usize = 6;

    /// A member a module does not carry, named beside the members it does.
    fn missing_from_module(&mut self, qualifier: &str, member: &str, span: Span) {
        let door = format!("{qualifier}.");
        let known: Vec<&str> = self
            .functions
            .keys()
            .chain(self.generic_functions.keys())
            .filter_map(|name| name.strip_prefix(&door))
            .filter(|known| *known != "main")
            .collect();
        let mut diagnostic = Diagnostic::error(
            code::UNDECLARED,
            format!("no `{member}` is written in `{qualifier}`"),
        )
        .with_span(span)
        .with_label(format!("`{qualifier}` has no such member"));
        if let Some(meant) = similar_name(member, known.iter().copied()) {
            diagnostic = diagnostic.with_help(format!("`{qualifier}` has `{meant}`"));
        } else if !known.is_empty() {
            let mut written = known.clone();
            written.sort_unstable();
            written.dedup();
            let total = written.len();
            let nearest = closest_names(member, written.iter().copied(), Self::CLOSEST_SAID);
            let said = nearest.join(", ");
            let rest = total - nearest.len();
            diagnostic = diagnostic.with_help(if rest == 0 {
                format!("`{qualifier}` writes {said}")
            } else {
                format!("`{qualifier}` writes {total} members, among them {said}")
            });
        }
        self.report(span, diagnostic);
    }

    fn call_signature(&mut self, signature: &Signature, args: &[Expr], span: Span) -> Ty {
        let named: Vec<&str> = signature.names.iter().map(|name| name.as_str()).collect();
        for complaint in argument_names(&signature.spelled, &named, args) {
            self.diagnostics.push(complaint);
        }
        if signature.check_arguments {
            // The zip stops at the shorter side: an arity miss is reported
            // where the arity lives, and arguments past a C declaration's
            // written list are the callee's to interpret.
            for (argument, param) in args.iter().zip(&signature.params) {
                if signature.external {
                    // A C slot adopts what literals bring to it — an integer
                    // takes the `c_int`, a `c".."` takes the pointer shape —
                    // and a `string` crosses to any pointer slot: that is
                    // what the boundary converts, not the lattice.
                    let want =
                        if param.is_pointer() || option_of_pointer(param) || param.is_integral() {
                            Some(param)
                        } else {
                            None
                        };
                    let got = self.typed(argument, want);
                    if got == Ty::Str && (param.is_pointer() || option_of_pointer(param)) {
                        continue;
                    }
                    self.coerce(got, param, argument.span());
                    continue;
                }
                self.expect(argument, param);
            }
            for argument in args.iter().skip(signature.params.len()) {
                let _ = self.infer(argument);
            }
        } else {
            for argument in args {
                let _ = self.infer(argument);
            }
        }
        let _ = span;
        signature.result.clone()
    }

    // ----------------------------------------------------------- statements

    fn function(&mut self, function: &dux_ast::FnDecl, receiver: Option<&str>, owner: &Ty) {
        let named = format!("{}{}", self.home, function.name.name);
        self.pending_use.clear();
        let cell_mark = self.pending.len();
        // A `fn` written where a value goes is read with the shape the place
        // it landed in answered for it, not with the marks it was written with.
        let shape = self.filled.get(&named).cloned();
        self.result = match &shape {
            Some(Ty::Function { result, .. }) => (**result).clone(),
            _ => match &function.return_ty {
                Some(ty) => self.resolve_type(ty),
                None => Ty::Unit,
            },
        };
        let saved_returns = std::mem::take(&mut self.returns);
        self.reading.insert(named.clone());
        self.in_main = receiver.is_none() && function.name.name == "main";
        self.scopes.push(Vec::new());
        for (index, parameter) in function.params.iter().enumerate() {
            let shape_ty = match &shape {
                Some(Ty::Function { params, .. }) if params.len() == function.params.len() => {
                    Some(params[index].clone())
                }
                _ => None,
            };
            let ty = if let Some(ty) = shape_ty {
                ty
            } else if parameter.name.name == "self" {
                match receiver {
                    Some(_) => match &parameter.ty {
                        Type::Named { name, args, .. }
                            if args.is_empty()
                                && !name.is_empty()
                                && name.as_str() != "self"
                                && self.resolve_type(&parameter.ty) != Ty::Opaque =>
                        {
                            self.resolve_type(&parameter.ty)
                        }
                        Type::Pointer { .. } => Ty::Targeted(Box::new(owner.clone())),
                        _ => owner.clone(),
                    },
                    None => self.resolve_type(&parameter.ty),
                }
            } else {
                self.resolve_type(&parameter.ty)
            };
            self.define(&parameter.name.name, ty, false);
        }
        // A default is read where the function was written: what stands in it
        // must be what its parameter asks for, since that is what a call that
        // leaves the argument out hands over.
        for parameter in &function.params {
            let Some(written) = &parameter.default else {
                continue;
            };
            let Some(held) = self.lookup(&parameter.name.name) else {
                continue;
            };
            let asked = held.ty.clone();
            self.expect(written, &asked);
        }
        for statement in &function.body.stmts {
            self.statement(statement);
        }
        // A function that wrote no answer answers what its `return`s wrote;
        // what they wrote is then written down for the rest of the build.
        // Where a slot or a call has already answered, its answer stands.
        let answered = matches!(&self.filled.get(&named),
            Some(Ty::Function { result, .. }) if **result != Ty::Infer);
        if self.result == Ty::Infer && !answered {
            let returns = std::mem::take(&mut self.returns);
            if let Some(answer) = self.settle_answer(&returns, &function.name.name) {
                let entry = self.fills.entry(named.clone()).or_insert_with(|| Fill {
                    named: named.clone(),
                    params: function.params.iter().map(|p| p.ty.clone()).collect(),
                    return_ty: function.return_ty.clone(),
                });
                entry.return_ty = if answer == Ty::Unit {
                    None
                } else {
                    written_as(&answer, function.span)
                };
                // What the function answers is now known where it stands too.
                if let Some(table) = self.functions.get_mut(&named) {
                    if table.result == Ty::Infer {
                        table.result = answer.clone();
                    }
                }
                if let Some(Ty::Function { result, .. }) = self.filled.get_mut(&named) {
                    if **result == Ty::Infer {
                        *result = Box::new(answer);
                    }
                }
            }
        }
        self.returns = saved_returns;
        self.reading.remove(&named);
        let _ = function.body.span;
        // Every literal width this function left unwritten answers with its
        // default now, and every binding that waited writes that answer into
        // the source for the rest of the build to read.
        self.pending_use.clear();
        let waited: Vec<Pending> = self.pending.drain(cell_mark..).collect();
        for cell in waited {
            if cell.names.is_empty() {
                continue;
            }
            let answered = cell.settled.unwrap_or_else(|| cell.holds.defaulted());
            for (bound, at) in cell.names {
                self.binding_notes.push(BindingNote {
                    function: named.clone(),
                    name: bound,
                    span: at,
                    ty: answered.clone(),
                });
            }
        }
        self.scopes.pop();
    }

    /// The traits, and every `impl` of one, before any body is read: a body
    /// says what a name stands for only once the traits that name it are on
    /// the table.
    fn collect_traits(&mut self) {
        let scoped = self.scoped.clone();
        for entry in scoped.iter() {
            let Decl::Trait(definition) = entry.decl else {
                continue;
            };
            self.home = entry.home.clone();
            let named = format!("{}{}", entry.home, definition.name.name);
            self.trait_params.insert(
                named.clone(),
                definition
                    .type_params
                    .iter()
                    .filter(|param| !param.is_const)
                    .map(|param| param.name.name.clone())
                    .collect(),
            );
            let methods = definition
                .methods
                .iter()
                .map(|method| TraitMethod {
                    named: named.clone(),
                    decl: method.clone(),
                })
                .collect();
            self.traits.insert(named, methods);
        }
        for entry in scoped.iter() {
            let Decl::Impl(block) = entry.decl else {
                continue;
            };
            let Some(written) = &block.trait_name else {
                continue;
            };
            self.home = entry.home.clone();
            let named = self.trait_written(&written.name);
            let owner = owner_named(&self.home, &block.type_name.name);
            let args = block
                .trait_args
                .iter()
                .map(|arg| self.resolve_type(arg))
                .collect();
            self.impls.push(TraitImpl {
                named,
                owner,
                args,
                params: block
                    .type_params
                    .iter()
                    .filter(|param| !param.is_const)
                    .map(|param| param.name.name.clone())
                    .collect(),
                bounds: self.stand_behind(&block.type_params),
                methods: block.methods.clone(),
            });
        }
        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
        for (position, answered) in self.impls.iter().enumerate() {
            index
                .entry(answered.owner.clone())
                .or_default()
                .push(position);
        }
        self.impl_index = index;
        self.home = std::sync::Arc::from("");
    }

    /// The trait a written name stands for, in the module that wrote it. The
    /// resolver has already refused a name that answers to nothing, so a name
    /// this pass cannot place keeps the spelling the program used.
    fn trait_written(&self, written: &str) -> String {
        let named = named_owner(&self.home, written);
        if self.traits.contains_key(&named) {
            return named;
        }
        if self.traits.contains_key(written) {
            return written.to_string();
        }
        if let Some(found) = self
            .traits
            .keys()
            .find(|key| key.rsplit('.').next().unwrap_or(key) == written)
        {
            return found.clone();
        }
        named
    }

    /// What a list of written type parameters must stand behind, by the name
    /// each bound's trait is known by in the module that wrote it.
    fn stand_behind(&self, params: &[dux_ast::TypeParam]) -> Vec<(String, Vec<String>)> {
        let mut bounds = Vec::new();
        for param in params {
            if param.is_const || param.bounds.is_empty() {
                continue;
            }
            bounds.push((
                param.name.name.clone(),
                param
                    .bounds
                    .iter()
                    .map(|bound| self.trait_written(&bound.name))
                    .collect(),
            ));
        }
        bounds
    }

    /// What a written type parameter stands for while the body it belongs to is
    /// read: the traits it was written to stand behind. A parameter with no
    /// bound is as silent as it has always been.
    fn parameter(&self, param: &dux_ast::TypeParam) -> Ty {
        if param.bounds.is_empty() {
            return Ty::Opaque;
        }
        Ty::Param {
            name: param.name.name.clone(),
            bounds: param
                .bounds
                .iter()
                .map(|bound| self.trait_written(&bound.name))
                .collect(),
        }
    }

    /// A trait's own methods. A method with a body is a default, and an
    /// ordinary body it is: read once, with `Self` standing for whatever type
    /// comes to implement the trait. A method without a body asks for one, and
    /// there is nothing here to read.
    fn trait_declaration(&mut self, definition: &dux_ast::TraitDecl) {
        let named = format!("{}{}", self.home, definition.name.name);
        let stood = Ty::Param {
            name: "Self".to_string(),
            bounds: vec![named],
        };
        let saved = std::mem::take(&mut self.instantiation);
        let mut stood_by = vec![("Self".to_string(), stood.clone())];
        stood_by.extend(
            definition
                .type_params
                .iter()
                .filter(|param| !param.is_const)
                .map(|param| (param.name.name.clone(), Ty::Opaque)),
        );
        self.instantiation = stood_by;
        for method in &definition.methods {
            if method.has_body {
                self.function(method, Some("Self"), &stood);
            }
        }
        self.instantiation = saved;
    }

    /// An `impl Trait for Type`: what the impl wrote answers what the trait
    /// asked, and every body is read with `Self` standing for the type that
    /// implements.
    fn trait_impl_block(&mut self, block: &ImplDecl) {
        let owner = owner_named(&self.home, &block.type_name.name);
        let asked = self
            .trait_of(block)
            .and_then(|named| self.traits.get(&named).cloned());
        let saved = std::mem::take(&mut self.instantiation);
        let mut bound: Vec<(String, Ty)> = block
            .type_params
            .iter()
            .map(|param| (param.name.name.clone(), self.parameter(param)))
            .collect();
        // The type the impl implements is written with the impl's own
        // parameters in it, so they have to be standing before it is read.
        self.instantiation = bound.clone();
        let arguments: Vec<Ty> = block
            .type_args
            .iter()
            .map(|arg| self.resolve_type(arg))
            .collect();
        let trait_arguments: Vec<Ty> = block
            .trait_args
            .iter()
            .map(|arg| self.resolve_type(arg))
            .collect();
        let params = self
            .trait_of(block)
            .and_then(|named| self.trait_params.get(&named).cloned())
            .unwrap_or_default();
        bound.extend(params.into_iter().zip(trait_arguments));
        let stood = if self.enums.contains_key(owner.as_str()) {
            Ty::Enum {
                name: owner.clone(),
                args: arguments,
            }
        } else if !arguments.is_empty() {
            Ty::Instance {
                name: owner.clone(),
                args: arguments,
            }
        } else {
            match primitive(&owner) {
                Some(primitive) => primitive,
                None => Ty::Struct(owner.clone()),
            }
        };
        bound.push(("Self".to_string(), stood.clone()));
        self.instantiation = bound;
        for method in &block.methods {
            if let Some(asked) = &asked {
                if let Some(asked) = asked
                    .iter()
                    .find(|asked| asked.decl.name.name == method.name.name)
                {
                    self.answers(method, asked);
                }
            }
            self.function(method, Some(&owner), &stood);
        }
        self.instantiation = saved;
    }

    /// The trait an `impl` block answers for.
    fn trait_of(&self, block: &ImplDecl) -> Option<String> {
        let written = block.trait_name.as_ref()?;
        Some(self.trait_written(&written.name))
    }

    /// Does a method an `impl` wrote answer the method the trait asked for? The
    /// same parameters, in the same order, and the same thing back.
    fn answers(&mut self, written: &dux_ast::FnDecl, asked: &TraitMethod) {
        let mut missed = written.params.len() != asked.decl.params.len();
        if !missed {
            for (given, want) in written.params.iter().zip(asked.decl.params.iter()) {
                let given = self.resolve_type(&given.ty);
                let want = self.resolve_type(&want.ty);
                if !given.same(&want) {
                    missed = true;
                }
            }
        }
        let given = written
            .return_ty
            .as_ref()
            .map(|ty| self.resolve_type(ty))
            .unwrap_or(Ty::Unit);
        let want = asked
            .decl
            .return_ty
            .as_ref()
            .map(|ty| self.resolve_type(ty))
            .unwrap_or(Ty::Unit);
        if !given.same(&want) {
            missed = true;
        }
        if missed {
            self.report(
                written.name.span,
                Diagnostic::error(
                    code::MISSING_TRAIT_METHOD,
                    format!(
                        "`{}` does not answer what `{}.{}` asks",
                        written.name.name, asked.named, asked.decl.name.name
                    ),
                )
                .with_label("this `impl` answers the method differently than the trait wrote it")
                .with_note(format!(
                    "`{}.{}` asks for what its parameters were written to hold",
                    asked.named, asked.decl.name.name
                ))
                .with_help("make the parameters and the return type say what the trait says"),
            );
        }
    }

    /// Every `impl` that brings a method of this name to this type: the one the
    /// impl wrote, or the trait's default standing where the impl left it.
    fn through_traits(&self, ty: &Ty, method: &str) -> Vec<Through> {
        let Some(owner) = impl_key(ty) else {
            return Vec::new();
        };
        let mut reached = Vec::new();
        for index in self.impl_index.get(&owner).into_iter().flatten() {
            let imp = &self.impls[*index];
            let Some(asked) = self
                .traits
                .get(&imp.named)
                .and_then(|asked| asked.iter().find(|asked| asked.decl.name.name == method))
            else {
                continue;
            };
            let written = imp.methods.iter().find(|decl| decl.name.name == method);
            let answer = match written {
                Some(decl) => Some(decl.clone()),
                None if asked.decl.has_body => Some(asked.decl.clone()),
                None => None,
            };
            let Some(decl) = answer else { continue };
            reached.push(Through {
                imp: Some(imp.clone()),
                asked: asked.clone(),
                decl,
            });
        }
        reached
    }

    /// A call spelled out: `Trait.method(value)`, where the trait is named
    /// rather than reached through the dot. The first argument is the receiver,
    /// and which `impl` answers is said by what that argument is.
    fn spelled_out(
        &mut self,
        qualifier: &str,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        let named = self.trait_written(qualifier);
        if !self.traits.contains_key(&named)
            || !same_name(qualifier, named.rsplit('.').next().unwrap_or(&named))
                && !same_name(qualifier, &named)
        {
            return None;
        }
        let asked = self
            .traits
            .get(&named)?
            .iter()
            .find(|asked| asked.decl.name.name == method)?
            .clone();
        if args.is_empty() {
            for argument in args {
                let _ = self.infer(argument);
            }
            self.report(
                span,
                Diagnostic::error(
                    code::AMBIGUOUS_TRAIT_METHOD,
                    format!("`{qualifier}.{method}` needs the type it is called on"),
                )
                .with_label("a trait says what many types can do")
                .with_help(format!(
                    "write `Type.{method}(..)`, or call it through a value: `value.{method}()`"
                )),
            );
            return Some(Ty::Opaque);
        }
        let receiver = self.infer(&args[0]);
        let stood = receiver
            .target()
            .cloned()
            .unwrap_or_else(|| receiver.clone());
        if stood.param().is_some() {
            let saved = std::mem::take(&mut self.instantiation);
            self.instantiation = vec![("Self".to_string(), stood.clone())];
            let outcome = self.signature_of(&asked.decl, &stood, args, span);
            self.instantiation = saved;
            return Some(outcome);
        }
        let matched: Vec<TraitImpl> = self
            .impls
            .iter()
            .filter(|imp| {
                same_name(&imp.named, &named) && Some(imp.owner.clone()) == impl_key(&stood)
            })
            .cloned()
            .collect();
        if matched.len() > 1 {
            self.report(
                span,
                Diagnostic::error(
                    code::AMBIGUOUS_TRAIT_METHOD,
                    format!("there is more than one `impl {named}` for {}", stood.name()),
                )
                .with_label("the call cannot say which `impl` it means")
                .with_note(
                    "two `impl`s answer one trait for one type through different arguments, so \
                     the call cannot say which one it means",
                ),
            );
        }
        let Some(imp) = matched.into_iter().next() else {
            self.report(
                span,
                Diagnostic::error(
                    code::NO_TRAIT_IMPL,
                    format!(
                        "the trait bound `{}: {named}` is not satisfied",
                        stood.name()
                    ),
                )
                .with_label("unsatisfied trait bound")
                .with_note(format!(
                    "`{qualifier}.{method}` is asked of a value of this type"
                ))
                .with_help(format!(
                    "the trait `{named}` is not implemented for `{}`",
                    stood.name()
                )),
            );
            return Some(Ty::Opaque);
        };
        let written = imp.methods.iter().find(|decl| decl.name.name == method);
        let answer = match written {
            Some(decl) => Some(decl.clone()),
            None if asked.decl.has_body => Some(asked.decl.clone()),
            None => None,
        };
        let Some(decl) = answer else {
            self.report(
                span,
                Diagnostic::error(
                    code::MISSING_TRAIT_METHOD,
                    format!(
                        "not all trait items implemented: `{method}` is missing from `impl {named} for {}`",
                        stood.name()
                    ),
                )
                .with_note("the trait has no default for it either"),
            );
            return Some(Ty::Opaque);
        };
        let reached = Through {
            imp: Some(imp),
            asked,
            decl,
        };
        // The first argument is what the method is called on. It is the
        // receiver, not an argument, exactly as it is when the call walks off
        // a dot.
        Some(self.call_through(&stood, &reached, &args[1..], span))
    }

    /// A call that reaches its method through a trait rather than through the
    /// type's own `impl`. Two traits that both name the method and both reach
    /// the type is the program's mistake: which body runs is not said, and
    /// guessing is worse than stopping.
    fn reached(&mut self, base: &Ty, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        let mut reached = self.through_traits(base, name);
        if reached.is_empty() {
            return None;
        }
        if reached.len() > 1 {
            let first = reached[0].asked.named.clone();
            if reached.iter().all(|reached| reached.asked.named == first) {
                self.report(
                    span,
                    Diagnostic::error(
                        code::AMBIGUOUS_TRAIT_METHOD,
                        format!(
                            "`{name}` answers to {} `impl`s of `{first}` for {}",
                            reached.len(),
                            base.name()
                        ),
                    )
                    .with_label("the call cannot say which `impl` it means")
                    .with_note(
                        "one type may answer one trait through several arguments, so \
                         a dot-call cannot say which one it means",
                    ),
                );
            } else {
                let named = reached
                    .iter()
                    .map(|reached| format!("`{}`", reached.asked.named))
                    .collect::<Vec<_>>()
                    .join(" and ");
                self.report(
                    span,
                    Diagnostic::error(
                        code::AMBIGUOUS_TRAIT_METHOD,
                        format!(
                            "`{name}` is brought to `{}` by more than one trait: {named}",
                            base.name()
                        ),
                    )
                    .with_label("the call cannot say which trait it means")
                    .with_help(format!(
                        "spell the call out: `Trait.{name}({})` says which one is meant",
                        base.name()
                    )),
                );
            }
        }
        let reached = reached.remove(0);
        Some(self.call_through(base, &reached, args, span))
    }

    /// A method called on a value whose type is a bounded parameter: the bounds
    /// answer, or nothing does. The trait's own declaration is the signature —
    /// which `impl` will stand behind the call is not known here, and it does
    /// not change what the call gives back.
    fn within_bounds(&mut self, stood: &Ty, name: &str, args: &[Expr], span: Span) -> Ty {
        let Ty::Param { bounds, .. } = stood else {
            return Ty::Opaque;
        };
        let mut answers = Vec::new();
        for bound in bounds {
            if let Some(asked) = self
                .traits
                .get(bound)
                .and_then(|asked| asked.iter().find(|asked| asked.decl.name.name == name))
            {
                answers.push(asked.clone());
            }
        }
        if answers.is_empty() {
            for argument in args {
                let _ = self.infer(argument);
            }
            self.report(
                span,
                Diagnostic::error(
                    code::NOT_A_TRAIT_METHOD,
                    format!("no method `{name}` found for `{}`", stood.name()),
                )
                .with_label("a bounded parameter has only the methods its bounds name")
                .with_help(format!(
                    "name `{name}` in a trait, and put that trait on `{}`",
                    stood.name()
                )),
            );
            return Ty::Opaque;
        }
        if answers.len() > 1 {
            let named = answers
                .iter()
                .map(|asked| format!("`{}`", asked.named))
                .collect::<Vec<_>>()
                .join(" and ");
            self.report(
                span,
                Diagnostic::error(
                    code::AMBIGUOUS_TRAIT_METHOD,
                    format!("`{name}` is named by more than one bound: {named}"),
                )
                .with_label("the call cannot say which bound it means")
                .with_help(format!(
                    "write `Trait::{name}({})` to say which trait is meant",
                    stood.name()
                )),
            );
        }
        let asked = answers.remove(0);
        let decl = asked.decl.clone();
        let saved = std::mem::take(&mut self.instantiation);
        self.instantiation = vec![("Self".to_string(), stood.clone())];
        let outcome = self.signature_of(&decl, stood, args, span);
        self.instantiation = saved;
        outcome
    }

    /// Check a call against a method as it was written. The receiver came
    /// before the dot, so it is not among the arguments — unless the method
    /// takes no receiver at all, in which case every argument is counted.
    fn signature_of(
        &mut self,
        decl: &dux_ast::FnDecl,
        stood: &Ty,
        args: &[Expr],
        span: Span,
    ) -> Ty {
        let saved = self.receiver.replace(stood.clone());
        let mut params = Vec::new();
        let mut names = Vec::new();
        for param in &decl.params {
            params.push(self.resolve_type(&param.ty));
            names.push(param.name.name.clone());
        }
        let mut required = crate::needed(decl);
        if decl.params.first().is_some_and(|p| p.name.name == "self")
            && params.len() == args.len() + 1
        {
            params.remove(0);
            names.remove(0);
            required = required.saturating_sub(1);
        }
        let result = decl
            .return_ty
            .as_ref()
            .map(|ty| self.resolve_type(ty))
            .unwrap_or(Ty::Unit);
        let outcome = self.call_signature(
            &Signature {
                params,
                names,
                required,
                spelled: decl.name.name.clone(),
                result,
                check_arguments: true,
                external: false,
            },
            args,
            span,
        );
        self.receiver = saved;
        outcome
    }

    /// A call that reaches a method through a trait. The `impl` says where the
    /// body is; a generic `impl` and a default are each read once more with the
    /// receiver's arguments in place of the `impl`'s parameters.
    fn call_through(&mut self, stood: &Ty, reached: &Through, args: &[Expr], span: Span) -> Ty {
        let saved = std::mem::take(&mut self.instantiation);
        // What `Self` stands for is the type the receiver has, and a literal
        // has the type it would be written as: the `Self` of `3.at_least(4)`
        // is `int`, not the literal 3.
        let stood = &settled(stood);
        self.instantiation = vec![("Self".to_string(), stood.clone())];
        let mut answered = true;
        if let Some(imp) = &reached.imp {
            if let Some((_, given)) = stood.record() {
                for (param, given) in imp.params.iter().zip(given) {
                    self.instantiation.push((param.clone(), given.clone()));
                }
            }
            // The receiver's arguments fill in the `impl`'s own parameters, so
            // they answer for them the same way a call's arguments do.
            answered = self.bounds_answered(&imp.bounds, span);
        }
        let outcome = self.signature_of(&reached.decl, stood, args, span);
        let again = reached
            .imp
            .as_ref()
            .is_some_and(|imp| !imp.params.is_empty())
            || reached.imp.is_none();
        if again && answered && reached.decl.has_body {
            let asked = format!("{}.{}", stood.name(), reached.decl.name.name);
            self.read_body(
                &reached.decl.params,
                &outcome,
                &reached.decl.body,
                &asked,
                &format!("{}.{}", reached.asked.named, reached.decl.name.name),
                span,
            );
        }
        self.instantiation = saved;
        outcome
    }

    /// The traits a call must answer for the parameters it fills in: what a
    /// call puts in a parameter's place stands behind everything the parameter
    /// was written to require.
    fn bounds_answered(&mut self, bounds: &[(String, Vec<String>)], span: Span) -> bool {
        let bound = self.instantiation.clone();
        let mut answered = true;
        for (param, asked) in bounds {
            let Some((_, given)) = bound.iter().find(|(name, _)| name == param) else {
                continue;
            };
            for named in asked {
                let said = self.diagnostics.len();
                self.answers_bound(param, named, given, span);
                answered &= self.diagnostics.len() == said;
            }
        }
        answered
    }

    /// Does one type stand behind one trait?
    fn answers_bound(&mut self, param: &str, named: &str, given: &Ty, span: Span) {
        if *given == Ty::Opaque {
            return;
        }
        if let Ty::Param { bounds, .. } = given {
            if !bounds.iter().any(|bound| same_name(bound, named)) {
                let carried = bounds
                    .iter()
                    .map(|bound| format!("`{bound}`"))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.report(
                    span,
                    Diagnostic::error(
                        code::BOUND_NOT_SATISFIED,
                        format!(
                            "the trait bound `{}: {named}` is not satisfied",
                            given.name()
                        ),
                    )
                    .with_label("unsatisfied trait bound")
                    .with_note(format!("`{param}` was written to require `{named}`"))
                    .with_help(format!(
                        "`{}` carries {}",
                        given.name(),
                        if carried.is_empty() {
                            "no bounds at all"
                        } else {
                            &carried
                        },
                    )),
                );
            }
            return;
        }
        if self.stands_behind(named, given) {
            return;
        }
        self.report(
            span,
            Diagnostic::error(
                code::NO_TRAIT_IMPL,
                format!(
                    "the trait bound `{}: {named}` is not satisfied",
                    given.name()
                ),
            )
            .with_label("unsatisfied trait bound")
            .with_note(format!("`{param}` was written to require `{named}`"))
            .with_help(format!(
                "the trait `{named}` is not implemented for `{}`",
                given.name()
            )),
        );
    }

    /// Did the program write an `impl` of this trait for this type?
    fn stands_behind(&self, named: &str, ty: &Ty) -> bool {
        let Some(owner) = impl_key(ty) else {
            return false;
        };
        self.impls
            .iter()
            .any(|imp| same_name(&imp.named, named) && imp.owner == owner)
    }

    fn impl_block(&mut self, block: &ImplDecl) {
        let saved = std::mem::take(&mut self.instantiation);
        self.instantiation = block
            .type_params
            .iter()
            .map(|param| (param.name.name.clone(), self.parameter(param)))
            .collect();
        let owner = owner_named(&self.home, &block.type_name.name);
        // A bare `self` names the type the `impl` extends, filled with that
        // `impl`'s own parameters: a method of `impl Cell<T>` reads its
        // receiver as `Cell<T>`, symbolic and all.
        // The receiver is the type the `impl` wrote, filled with the `impl`'s
        // own parameters: a bounded parameter is a type of its own there, and
        // a field written `[]K` means the same `K` the body writes.
        let arguments: Vec<Ty> = self
            .instantiation
            .iter()
            .map(|(_, stood)| stood.clone())
            .collect();
        // A sum type is a sum type whether or not the `impl` filled anything
        // in: a method of `enum Shape` reads its receiver as `Shape`, and only
        // then can it match on it.
        let receiver = if self.enums.contains_key(owner.as_str()) {
            Ty::Enum {
                name: owner.clone(),
                args: arguments,
            }
        } else if arguments.is_empty() {
            Ty::Struct(owner.clone())
        } else {
            Ty::Instance {
                name: owner.clone(),
                args: arguments,
            }
        };
        for method in &block.methods {
            // A method's own parameters stand in the body just as the `impl`'s
            // do: symbolic, bounded, and answered again at every call.
            if !method.type_params.is_empty() {
                let base = self.instantiation.clone();
                for param in &method.type_params {
                    if param.is_const {
                        continue;
                    }
                    self.instantiation
                        .push((param.name.name.clone(), self.parameter(param)));
                }
                self.function(method, Some(&owner), &receiver);
                self.instantiation = base;
                continue;
            }
            self.function(method, Some(&owner), &receiver);
        }
        self.instantiation = saved;
    }

    fn block(&mut self, block: &Block) {
        self.scopes.push(Vec::new());
        for statement in &block.stmts {
            self.statement(statement);
        }
        self.scopes.pop();
    }

    /// A block in value position stores its tail expression twice: as the
    /// last statement and as the block's value. Check the statements once.
    fn value_block(&mut self, block: &Block, value: &Expr) {
        self.scopes.push(Vec::new());
        let tail = block.stmts.len().saturating_sub(1);
        for (index, statement) in block.stmts.iter().enumerate() {
            if index == tail
                && matches!(statement, Stmt::Expr { expr, .. } if expr.span() == value.span())
            {
                continue;
            }
            self.statement(statement);
        }
        self.scopes.pop();
    }

    fn statement(&mut self, statement: &Stmt) {
        self.pending_use.clear();
        match statement {
            Stmt::Binding {
                name,
                ty,
                value,
                span,
            } => self.binding(&name.name, ty.as_ref(), value.as_ref(), *span),
            Stmt::Assign {
                target,
                op,
                value,
                span,
            } => self.assignment(target, *op, value, *span),
            Stmt::Expr { expr, .. } => {
                let _ = self.infer(expr);
            }
            Stmt::Return { value, span } => self.return_stmt(value.as_ref(), *span),
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
            Stmt::Defer { stmt, .. } => self.statement(stmt),
            Stmt::Block { block, .. } => self.block(block),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let bound = self.condition(cond);
                self.block(then_branch);
                if bound {
                    self.scopes.pop();
                }
                if let Some(other) = else_branch {
                    match &**other {
                        Stmt::Block { block, .. } => self.block(block),
                        other => self.statement(other),
                    }
                }
            }
            Stmt::Loop { body, .. } => self.block(body),
            Stmt::For { kind, body, span } => {
                let _ = span;
                self.scopes.push(Vec::new());
                match kind {
                    ForKind::Condition { cond } => {
                        let bound = self.condition(cond);
                        self.block(body);
                        if bound {
                            self.scopes.pop();
                        }
                    }
                    ForKind::ThreeClause { init, cond, step } => {
                        self.statement(init);
                        let bound = self.condition(cond);
                        self.scopes.push(Vec::new());
                        for statement in &body.stmts {
                            self.statement(statement);
                        }
                        self.scopes.pop();
                        if bound {
                            self.scopes.pop();
                        }
                        self.statement(step);
                    }
                    ForKind::In {
                        index,
                        value,
                        iterable,
                    } => {
                        let is_range = matches!(iterable, Expr::Range { .. });
                        let stood = self.infer(iterable);
                        let element = match &stood {
                            Ty::Array(inner) | Ty::Slice(inner) => Some((**inner).clone()),
                            Ty::Str => Some(Ty::U8),
                            _ => None,
                        };
                        let walked = element.is_none() && !is_range;
                        if let Some(index) = index {
                            if walked {
                                self.report(
                                    index.span,
                                    Diagnostic::error(
                                        code::TYPE_MISMATCH,
                                        format!(
                                            "`for i, v in` counts places, and a `{}` walks no places",
                                            stood.name()
                                        ),
                                    )
                                    .with_label("this has nothing to count")
                                    .with_help(
                                        "walk the value for its items alone: `for v in value { }`,",
                                    ),
                                );
                            }
                            let ty = if is_range || walked {
                                Ty::Opaque
                            } else {
                                Ty::I64
                            };
                            self.define(&index.name, ty, false);
                        }
                        let value_ty = match element.or(if is_range { Some(Ty::I64) } else { None })
                        {
                            Some(ty) => ty,
                            None => self.walked_by(&stood, iterable).unwrap_or(Ty::Opaque),
                        };
                        self.define(&value.name, value_ty, false);
                        for statement in &body.stmts {
                            self.statement(statement);
                        }
                    }
                }
                self.scopes.pop();
            }
            Stmt::Match {
                subject,
                arms,
                span,
            } => {
                let subject = self.infer(subject);
                // A `match` reads its subject as a value of some one width;
                // a waiting literal standing there takes its default.
                self.settle_uses();
                let _ = self.arms(arms, &subject, None, *span);
            }
            Stmt::Error { .. } => {}
        }
    }

    /// Walk the arms of a `match`. Each arm binds its own names, its body must
    /// agree with the others on one type when the `match` is a value, and
    /// together the arms must reach every value of the subject (DESIGN 4.4).
    fn arms(&mut self, arms: &[MatchArm], subject: &Ty, expected: Option<&Ty>, span: Span) -> Ty {
        let mut joined: Option<Ty> = None;
        let mut coverage = self.coverage(subject);
        for arm in arms {
            self.scopes.push(Vec::new());
            coverage.guarded = arm.guard.is_some();
            let reach = self.cover_of(&arm.pattern, subject);
            let covers = self.pattern(&arm.pattern, subject);
            if covers {
                coverage.mark(&Cover::Whole);
            } else {
                coverage.mark(&reach);
            }
            if let Some(guard) = &arm.guard {
                let ty = self.infer(guard);
                self.require_bool(ty, guard.span(), "the `if` of a `match` arm needs a `bool`");
            }
            let arm_ty = match &arm.body {
                dux_ast::MatchBody::Expr(expr) => self.expression_in(expr, expected),
                dux_ast::MatchBody::Block(block) => self.block_value(block, expected),
                dux_ast::MatchBody::Stmt(stmt) => {
                    self.statement(stmt);
                    match stmt {
                        Stmt::Return { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => {
                            Ty::Never
                        }
                        _ => Ty::Unit,
                    }
                }
            };
            joined = Some(match joined {
                None => arm_ty,
                Some(known) => self.meet(known, arm_ty, arm.span, "a `match`"),
            });
            self.scopes.pop();
        }
        coverage.finish(self, subject, span);
        match joined {
            Some(ty) => ty,
            None => {
                if expected.is_none() {
                    self.error(
                        code::TYPE_MISMATCH,
                        "a `match` with no arms has no value",
                        span,
                    );
                }
                expected.cloned().unwrap_or(Ty::Opaque)
            }
        }
    }

    /// What a `for .. in` hands the loop for every step of a value that is not
    /// a range, an array, a slice or a string. The loop asks the value for its
    /// next item until the answer comes back `None`, so the value has to answer
    /// `next`, that answer has to be an `Option`, and the walk has to move the
    /// value along: a `next` that takes `self` by value is handed a fresh copy
    /// every time and never gets past the first item.
    fn walked_by(&mut self, stood: &Ty, iterable: &Expr) -> Option<Ty> {
        let owner = match stood {
            Ty::Struct(name) | Ty::Instance { name, .. } | Ty::Enum { name, .. } => name.clone(),
            // A value whose type the checker never learned: what was wrong with
            // it has been said once already.
            Ty::Opaque => return None,
            _ => {
                self.cannot_walk(stood, iterable);
                return None;
            }
        };
        let answer = self.next_answer_of(&owner, stood, iterable)?;
        if !self.steps_forward(&owner) {
            self.report(
                iterable.span(),
                Diagnostic::error(
                    code::TYPE_MISMATCH,
                    format!(
                        "`{}` walks with a `next` that takes `self` by value",
                        stood.name()
                    ),
                )
                .with_label("a walk that starts from a copy never gets further")
                .with_help("take the walk's own place: `fn next(self: *Self) -> Option<T>`"),
            );
        }
        match answer {
            Ty::Enum { name, args } if variant_of_name(&name) == "Option" && args.len() == 1 => {
                Some(args[0].clone())
            }
            // The call was refused where it was read, and what it answers is
            // nobody's business now.
            Ty::Opaque => None,
            other => {
                self.report(
                    iterable.span(),
                    Diagnostic::error(
                        code::TYPE_MISMATCH,
                        format!(
                            "`for .. in` walks a value whose `next()` answers `Option<T>`, but this one answers `{}`",
                            other.name()
                        ),
                    )
                    .with_label("the walk ends when the answer is `None`")
                    .with_help("answer `Some(item)` for the next item, and `None` when there is none"),
                );
                None
            }
        }
    }

    /// What `next()` answers for this value, read the way a call reads it. A
    /// name the type's own `impl` brings is asked of the call itself; a name a
    /// trait brings is read off the `impl` that brought it, because which item
    /// type a trait carries is written there and not on the trait.
    fn next_answer_of(&mut self, owner: &str, stood: &Ty, iterable: &Expr) -> Option<Ty> {
        let key = (owner.to_string(), "next".to_string());
        if self.methods.contains_key(&key) || self.generic_methods.contains_key(&key) {
            let asked = Expr::Call {
                callee: Box::new(Expr::Field {
                    base: Box::new(iterable.clone()),
                    name: dux_ast::Ident::new("next", iterable.span()),
                    span: iterable.span(),
                }),
                args: Vec::new(),
                span: iterable.span(),
            };
            return Some(self.infer(&asked));
        }
        let mut reached = self.through_traits(stood, "next");
        let Some(reached) = reached.pop() else {
            self.cannot_walk(stood, iterable);
            return None;
        };
        let Some(written) = reached.decl.return_ty.as_ref() else {
            return Some(Ty::Unit);
        };
        let saved = std::mem::take(&mut self.instantiation);
        self.instantiation = vec![("Self".to_string(), stood.clone())];
        let answered = self.resolve_type(written);
        self.instantiation = saved;
        Some(answered)
    }

    /// Does the `next` this type walks with move the value along? Only a
    /// `self` taken by pointer does, and the walk is over one value.
    fn steps_forward(&self, owner: &str) -> bool {
        let entries = self.scoped.clone();
        for entry in entries.iter() {
            let Decl::Impl(block) = entry.decl else {
                continue;
            };
            if !same_name(&format!("{}{}", entry.home, block.type_name.name), owner) {
                continue;
            }
            let Some(next) = block
                .methods
                .iter()
                .find(|method| method.name.name == "next")
            else {
                continue;
            };
            let Some(receiver) = next.params.first() else {
                return false;
            };
            return matches!(receiver.ty, dux_ast::Type::Pointer { .. });
        }
        true
    }

    /// Say that a value has no way to walk a step at a time (nothing else in
    /// the language does, so this is the program's mistake to fix).
    fn cannot_walk(&mut self, stood: &Ty, iterable: &Expr) {
        self.report(
            iterable.span(),
            Diagnostic::error(
                code::TYPE_MISMATCH,
                format!("`for .. in` cannot walk a `{}`", stood.name()),
            )
            .with_label("nothing here walks a step at a time")
            .with_help(
                "a `for .. in` walks a range, an array, a slice, a string, or a value \
                 whose `next()` answers `Option<T>`",
            ),
        );
    }

    /// A block in arm position: its statements run, its last expression is its value.
    fn block_value(&mut self, block: &Block, expected: Option<&Ty>) -> Ty {
        self.scopes.push(Vec::new());
        let mut value = None;
        let last = block.stmts.len().saturating_sub(1);
        for (index, statement) in block.stmts.iter().enumerate() {
            if index == last {
                if let Stmt::Expr { expr, .. } = statement {
                    value = Some(expr);
                    continue;
                }
            }
            self.statement(statement);
        }
        let ty = match value {
            Some(expr) => self.expression_in(expr, expected),
            None => Ty::Unit,
        };
        self.scopes.pop();
        ty
    }

    /// Check a control-flow head. A pattern condition binds, so it pushes the
    /// scope its bindings live in and answers `true` to say the caller owns the
    /// matching pop, which happens when the body has been checked.
    fn condition(&mut self, cond: &Expr) -> bool {
        self.pending_use.clear();
        if let Expr::CondBinding { pattern, value, .. } = cond {
            let subject = self.infer(value);
            self.scopes.push(Vec::new());
            let _ = self.pattern(pattern, &subject);
            return true;
        }
        let ty = self.infer(cond);
        if ty != Ty::Opaque && ty != Ty::Bool {
            self.require_bool(ty, cond.span(), "this condition needs a `bool`");
        }
        false
    }

    fn binding(&mut self, name: &str, ty: Option<&Type>, value: Option<&Expr>, span: Span) {
        let declared = ty.map(|ty| self.resolve_type(ty));
        if let (None, Some(value)) = (&declared, value) {
            let seen = self.infer(value);
            // A literal's unwritten width waits for a use to answer it, in a
            // body the checker reads once with its own types; anywhere a
            // parameter still stands for many types, nothing waits.
            if self.instantiation.is_empty() && matches!(seen, Ty::IntConst(_) | Ty::FloatConst(_))
            {
                let uses = std::mem::take(&mut self.pending_use);
                let cell = match uses.first() {
                    Some(&first) => {
                        for &other in &uses[1..] {
                            self.share(first, other);
                        }
                        self.add_name(first, name, span);
                        first
                    }
                    None => self.new_cell(seen.clone(), name, span),
                };
                self.define_pending(name, seen, cell);
                return;
            }
            self.define(name, seen.defaulted(), false);
            return;
        }
        let bound = match &declared {
            Some(to) => {
                if let Some(value) = value {
                    self.expect(value, to);
                }
                to.clone()
            }
            None => Ty::Opaque,
        };
        self.define(name, bound, false);
    }

    /// The width an assignment writes into a waiting binding: a literal the
    /// program wrote does not answer the width (it is checked against the
    /// width the binding would fall back to, and the wait goes on); anything
    /// else, and any compound assignment, ends the wait at that fallback.
    fn settled_slot(&mut self, cell: usize, op: AssignOp, value: &Expr) -> Ty {
        let root = self.root(cell);
        if let Some(settled) = self.pending[root].settled.clone() {
            return settled;
        }
        let holds = self.pending[root].holds.clone();
        if op == AssignOp::Set
            && matches!(
                value,
                Expr::Int { .. } | Expr::Float { .. } | Expr::Char { .. }
            )
        {
            return holds;
        }
        let gate = holds.defaulted();
        self.settle(root, gate.clone());
        gate
    }

    fn assignment(&mut self, target: &Expr, op: AssignOp, value: &Expr, span: Span) {
        if let Some(marked) = walks_a_chain(target) {
            self.error(
                code::TYPE_MISMATCH,
                "`.?` answers with a value, not a place to write into".to_string(),
                marked,
            );
            let _ = self.infer(value);
            return;
        }
        if let Expr::Ident {
            name,
            span: name_span,
        } = target
        {
            let existing = self
                .lookup(name)
                .map(|context| (context.ty.clone(), context.pending, context.is_const));
            match existing {
                Some((_, _, true)) => {
                    self.report(
                        *name_span,
                        Diagnostic::error(
                            code::ASSIGN_TO_CONST,
                            format!("cannot assign to `{name}`: it is a `const`"),
                        )
                        .with_label("a `const` is a value, not a place")
                        .with_help("a value that changes is a binding: `name := value`"),
                    );
                    return;
                }
                Some((to, cell, false)) => {
                    let to = match cell {
                        Some(cell) => self.settled_slot(cell, op, value),
                        None => to,
                    };
                    self.assigned_into(target, op, value, &to);
                    if op != AssignOp::Set {
                        self.compound(op, &to, span);
                    }
                    return;
                }
                None => {}
            }
        }
        if let Expr::Field { base, name, .. } = target {
            if let Some(root) = place_root(target) {
                if self.lookup(&root).is_some_and(|context| context.is_const) {
                    self.report(
                        target.span(),
                        Diagnostic::error(
                            code::ASSIGN_TO_CONST,
                            format!("`{root}` is a `const`, so you cannot assign to its fields"),
                        ),
                    );
                    return;
                }
            }
            let base = self.infer(base);
            let field = self.field_type(&base, &name.name, name.span);
            if field != Ty::Opaque {
                self.assigned_into(target, op, value, &field);
                if op != AssignOp::Set {
                    self.compound(op, &field, span);
                }
                return;
            }
            let _ = self.infer(value);
            return;
        }
        match target {
            Expr::Index { base, .. } => {
                let _ = self.infer(base);
            }
            Expr::Unary {
                op: UnaryOp::Load,
                operand,
                ..
            } => {
                let pointer = self.infer(operand);
                if let Some(written) = pointer.target().cloned() {
                    self.assigned_into(target, op, value, &written);
                    if op != AssignOp::Set {
                        self.compound(op, &written, span);
                    }
                    return;
                }
            }
            Expr::Unary { operand, .. } => {
                let _ = self.infer(operand);
            }
            _ => {}
        }
        let _ = self.infer(value);
    }

    /// What the right-hand side of an assignment has to be: the type of the
    /// place it lands in, except where the operator reads it differently. A
    /// pointer steps by a whole number of targets, and a shift counts with any
    /// whole number.
    /// Check an assigned value against the place it lands in, remembering the
    /// place so a type that does not fit is said as `a string does not fit the
    /// place point.tag writes`.
    fn assigned_into(&mut self, target: &Expr, op: AssignOp, value: &Expr, place: &Ty) {
        self.slot = place_said(target);
        self.assigned_value(op, value, place);
        self.slot = None;
    }

    fn assigned_value(&mut self, op: AssignOp, value: &Expr, place: &Ty) {
        if place.is_pointer() && matches!(op, AssignOp::Add | AssignOp::Sub) {
            self.expect(value, &Ty::I64);
            return;
        }
        if op.is_shift() {
            let count = self.infer(value).defaulted();
            self.shift_count(count, value.span());
            return;
        }
        self.expect(value, place);
    }

    fn compound(&mut self, op: AssignOp, target: &Ty, span: Span) {
        if *target == Ty::Opaque {
            return;
        }
        if op.is_bitwise() {
            if target.is_integral() {
                return;
            }
            if !matches!(
                target,
                Ty::Struct(_) | Ty::Instance { .. } | Ty::Enum { .. }
            ) {
                self.error(
                    code::TYPE_MISMATCH,
                    format!(
                        "`{}` needs whole numbers, not a `{}`",
                        op.symbol(),
                        target.name()
                    ),
                    span,
                );
                return;
            }
            // A record that answers `|` answers `|=`; the dispatch below says
            // so, and refuses the type that answers neither.
        }
        if target.is_numeric() || target.is_pointer() || *target == Ty::Str {
            return;
        }
        if matches!(target, Ty::Slice(_)) {
            return;
        }
        let Some((named, method, _, _)) = Self::operator(match op {
            AssignOp::Add => BinaryOp::Add,
            AssignOp::Sub => BinaryOp::Sub,
            AssignOp::Mul => BinaryOp::Mul,
            AssignOp::Div => BinaryOp::Div,
            AssignOp::Mod => BinaryOp::Mod,
            AssignOp::BitOr => BinaryOp::BitOr,
            AssignOp::BitAnd => BinaryOp::BitAnd,
            AssignOp::BitXor => BinaryOp::BitXor,
            AssignOp::Shl => BinaryOp::Shl,
            AssignOp::Shr => BinaryOp::Shr,
            AssignOp::Set => {
                self.error(
                    code::TYPE_MISMATCH,
                    format!("`{}` needs a number", op.symbol()),
                    span,
                );
                return;
            }
        }) else {
            return;
        };
        if let Some(out) =
            self.operator_answer(named, method, target, Some(target), op.symbol(), span)
        {
            if !out.same(target) {
                self.report(
                    span,
                    Diagnostic::error(
                        code::NO_OPERATOR_IMPL,
                        format!(
                            "`{}` moves the answer back into a `{}`, and this one gives back `{}`",
                            op.symbol(),
                            target.name(),
                            out.name()
                        ),
                    )
                    .with_note("a compound step is the plain one written out: the answer must fit the place"),
                );
            }
            return;
        }
        self.error(
            code::TYPE_MISMATCH,
            format!(
                "`{}` needs a number, not a `{}`",
                op.symbol(),
                target.name()
            ),
            span,
        );
    }

    fn return_stmt(&mut self, value: Option<&Expr>, span: Span) {
        let result = self.result.clone();
        match (value, &result) {
            (Some(value), Ty::Unit) => {
                let _ = self.infer(value);
                self.error(
                    code::TYPE_MISMATCH,
                    "`return` with a value in a function that results in nothing",
                    span,
                );
            }
            (Some(value), Ty::Infer) => {
                let seen = self.infer(value);
                // The answer of a function is a concrete thing; a waiting
                // literal standing where it is returned takes its default.
                self.settle_uses();
                let answer = seen.defaulted();
                self.returns.push((answer, value.span()));
            }
            (Some(value), to) => {
                self.expect(value, to);
            }
            (None, Ty::Unit) => {}
            (None, Ty::Infer) => self.returns.push((Ty::Unit, span)),
            (None, to) if self.in_main || to.is_integral() => {}
            (None, to) => {
                let _ = to;
                self.error(code::TYPE_MISMATCH, "`return` needs a value here", span);
            }
        }
    }

    // ---------------------------------------------------------------- driver

    fn run(mut self) -> (Vec<Diagnostic>, HashMap<String, Fill>, Vec<BindingNote>) {
        let entries = self.scoped.clone();
        for entry in entries.iter() {
            self.home = entry.home.clone();
            if let Decl::Impl(block) = entry.decl {
                for method in &block.methods {
                    if !block.is_conversion(method) {
                        continue;
                    }
                    let from = self.resolve_type(&method.params[0].ty);
                    if let Some(returned) = &method.return_ty {
                        let to = self.resolve_type(returned);
                        self.coercions.push((from, to));
                    }
                }
            }
        }
        self.home = std::sync::Arc::from("");
        let entries = self.scoped.clone();
        for entry in entries.iter() {
            let home = entry.home.clone();
            self.home = home.clone();
            let decl = entry.decl;
            let named = |name: &str| format!("{home}{name}");
            match decl {
                Decl::Const(decl) => {
                    let declared = decl.ty.as_ref().map(|ty| self.resolve_type(ty));
                    let bound = match &declared {
                        Some(to) => {
                            self.expect(&decl.value, to);
                            to.clone()
                        }
                        None => self.infer(&decl.value),
                    };
                    let name = named(&decl.name.name);
                    self.globals.insert(
                        name.clone(),
                        Context {
                            name,
                            ty: bound,
                            is_const: true,
                            pending: None,
                        },
                    );
                }
                Decl::Global(decl) => {
                    let declared = decl.ty.as_ref().map(|ty| self.resolve_type(ty));
                    let bound = match (&declared, &decl.value) {
                        (Some(to), Some(value)) => {
                            self.expect(value, to);
                            to.clone()
                        }
                        (Some(to), None) => to.clone(),
                        (None, Some(value)) => self.infer(value).defaulted(),
                        (None, None) => Ty::Opaque,
                    };
                    let name = named(&decl.name.name);
                    self.globals.insert(
                        name.clone(),
                        Context {
                            name,
                            ty: bound,
                            is_const: false,
                            pending: None,
                        },
                    );
                }
                _ => {}
            }
        }
        let entries = self.scoped.clone();
        for entry in entries.iter() {
            self.home = entry.home.clone();
            if let Decl::Struct(record) = entry.decl {
                for field in &record.fields {
                    let Some(value) = &field.default else {
                        continue;
                    };
                    let to = self.resolve_type(&field.ty);
                    self.expect(value, &to);
                }
            }
        }
        let entries = self.scoped.clone();
        for entry in entries.iter() {
            let home = entry.home.clone();
            self.home = home.clone();
            if let Decl::Impl(block) = entry.decl {
                let saved = std::mem::take(&mut self.instantiation);
                self.instantiation = block
                    .type_params
                    .iter()
                    .map(|param| (param.name.name.clone(), Ty::Opaque))
                    .collect();
                for method in &block.methods {
                    if block.trait_name.is_some() {
                        // A trait's methods belong to the trait: the type has
                        // them because it stands behind the trait, and a call
                        // reaches them that way rather than through the type's
                        // own table.
                        continue;
                    }
                    let owner = owner_named(&home, &block.owner_of(method));
                    let mut signature = self.signature(method, false);
                    let mut written = method.params.clone();
                    let receiver = if !written.is_empty() && written[0].name.name == "self" {
                        signature.params.remove(0);
                        signature.names.remove(0);
                        signature.required = signature.required.saturating_sub(1);
                        Some(written.remove(0))
                    } else {
                        None
                    };
                    if !block.type_params.is_empty() || !method.type_params.is_empty() {
                        let mut written_params: Vec<dux_ast::TypeParam> = block.type_params.clone();
                        written_params.extend(method.type_params.iter().cloned());
                        self.generic_methods.insert(
                            (owner.clone(), method.name.name.clone()),
                            GenericMethod {
                                params: block
                                    .type_params
                                    .iter()
                                    .map(|param| param.name.name.clone())
                                    .collect(),
                                method_params: method
                                    .type_params
                                    .iter()
                                    .filter(|param| !param.is_const)
                                    .map(|param| param.name.name.clone())
                                    .collect(),
                                bounds: self.stand_behind(&written_params),
                                receiver,
                                declared: written,
                                result: method.return_ty.clone(),
                                body: method.body.clone(),
                            },
                        );
                    }
                    self.methods
                        .insert((owner.clone(), method.name.name.clone()), signature);
                }
                self.instantiation = saved;
            }
        }
        let entries = self.scoped.clone();
        for entry in entries.iter() {
            self.home = entry.home.clone();
            match entry.decl {
                Decl::Fn(function) => {
                    // A `fn` whose parameters were left unwritten is read
                    // only once some use has answered them — and a use may
                    // itself stand in a function still waiting.
                    if !self
                        .filled
                        .contains_key(&format!("{}{}", self.home, function.name.name))
                        && left_unwritten(function)
                    {
                        self.deferred
                            .push((self.home.to_string(), function.clone()));
                        continue;
                    }
                    // A body is read with its own parameters in it: bounded
                    // ones stand for themselves, and the methods their bounds
                    // name are the only ones the body may call.
                    let saved = std::mem::take(&mut self.instantiation);
                    self.instantiation = function
                        .type_params
                        .iter()
                        .map(|param| (param.name.name.clone(), self.parameter(param)))
                        .collect();
                    self.function(function, None, &Ty::Unit);
                    self.instantiation = saved;
                }
                Decl::Trait(definition) => self.trait_declaration(definition),
                Decl::Impl(block) => {
                    if block.trait_name.is_some() {
                        self.trait_impl_block(block);
                    } else {
                        self.impl_block(block);
                    }
                }
                _ => {}
            }
        }
        self.home = std::sync::Arc::from("");
        self.read_the_deferred();
        self.home = std::sync::Arc::from("");
        (self.diagnostics, self.fills, self.binding_notes)
    }

    /// Read the functions that were held back because a `fn` written deeper
    /// owed them a type: an answer read from one use may settle another,
    /// until nothing more moves — and what is still unwritten says so.
    fn read_the_deferred(&mut self) {
        let mut waiting = std::mem::take(&mut self.deferred);
        loop {
            let mut still: Vec<(String, dux_ast::FnDecl)> = Vec::new();
            let mut read = false;
            for (home, function) in waiting {
                let named = format!("{}{}", home, function.name.name);
                let shape = self.filled.get(&named).cloned();
                if shape.is_some() {
                    read = true;
                    self.home = std::sync::Arc::from(home);
                    self.function(&function, None, &Ty::Unit);
                } else {
                    still.push((home, function));
                }
            }
            if still.is_empty() {
                return;
            }
            if !read {
                for (_, function) in still {
                    for parameter in &function.params {
                        if matches!(parameter.ty, Type::Infer { .. }) {
                            self.report(
                                parameter.span,
                                Diagnostic::error(
                                    code::MISSING_TYPE,
                                    format!(
                                        "nothing tells this `fn` what `{}` holds",
                                        parameter.name.name
                                    ),
                                )
                                .with_help(format!(
                                    "write its type where it is written: `{}: Type`",
                                    parameter.name.name
                                )),
                            );
                        }
                    }
                }
                return;
            }
            waiting = still;
        }
    }
}

/// The name a `struct` is known by from outside the module it lives in.
fn named_owner(home: &str, name: &str) -> String {
    format!("{home}{name}")
}

/// The type an `impl` is about, by the name that reaches it from wherever the
/// `impl` was written. A built-in belongs to no module, so no module's name
/// goes in front of it; a name already written with a module in front of it
/// has said where it lives.
/// The type a value of this shape is written as when the language needs to
/// name one: a literal number is an `int` or a `float`, which is what an
/// `impl` of a trait is written against.
fn settled(ty: &Ty) -> Ty {
    match ty {
        Ty::IntConst(_) => Ty::I32,
        Ty::FloatConst(_) => Ty::F64,
        other => other.clone(),
    }
}

fn owner_named(home: &str, name: &str) -> String {
    if name.contains('.') || primitive(name).is_some() {
        return name.to_string();
    }
    named_owner(home, name)
}

/// The name an `impl` of a trait is written under: a record by the name it is
/// known by, a primitive spelled the way the checker spells it. Together with
/// `impl_key` it answers the one question an `impl` gets asked: does this type
/// stand behind this trait?
fn impl_key(ty: &Ty) -> Option<String> {
    match ty {
        Ty::Opaque | Ty::Never | Ty::Unit | Ty::Param { .. } => None,
        // A literal is not a type of its own: the number written bare is an
        // `int` and the one with a point is a `float`, which is what the `impl`
        // of a trait was written for.
        Ty::IntConst(_) => Some("i32".to_string()),
        Ty::FloatConst(_) => Some("f64".to_string()),
        Ty::Struct(name) | Ty::Instance { name, .. } | Ty::Enum { name, .. } => Some(name.clone()),
        _ => Some(ty.name()),
    }
}

/// Does an operand on the right of an operator fit the argument an `impl`
/// answers? Its own type does, and an untyped number pours into a numeric
/// argument as it does everywhere else (D17).
fn operand_fits(arg: &Ty, given: &Ty) -> bool {
    if arg.same(given) {
        return true;
    }
    match given {
        Ty::FloatConst(_) => arg.is_float(),
        Ty::IntConst(_) => arg.is_integral() || arg.is_float(),
        _ => false,
    }
}

/// Do two spellings name the same trait, or the same record? A name written
/// with its module in front of it and the same name written inside that module
/// are one thing.
fn same_name(written: &str, named: &str) -> bool {
    written == named
        || written.ends_with(&format!(".{named}"))
        || named.ends_with(&format!(".{written}"))
}

/// Untyped constants keep their untyped-ness through arithmetic (D17), so a
/// `const KI = 1024` used as `page: usize = KI + 1` can still adopt `usize`.
/// Folding happens only over literal constants; a typed or opaque operand
/// drops into the ordinary lattice. Overflow falls back to `None` so the
/// concrete path reports it, never a silently wrapped value.
fn fold_constants(op: BinaryOp, left: &Ty, right: &Ty) -> Option<Ty> {
    match (left, right) {
        (Ty::IntConst(a), Ty::IntConst(b)) => {
            if op.is_comparison() {
                return Some(Ty::Bool);
            }
            let value = match op {
                BinaryOp::Add => a.checked_add(*b),
                BinaryOp::Sub => a.checked_sub(*b),
                BinaryOp::Mul => a.checked_mul(*b),
                BinaryOp::Div => a.checked_div(*b),
                BinaryOp::Mod => a.checked_rem(*b),
                BinaryOp::BitOr => Some(a | b),
                BinaryOp::BitAnd => Some(a & b),
                BinaryOp::BitXor => Some(a ^ b),
                BinaryOp::Shl => shift_count_of(*b).and_then(|count| a.checked_shl(count)),
                BinaryOp::Shr => shift_count_of(*b).and_then(|count| a.checked_shr(count)),
                _ => None,
            }?;
            Some(Ty::IntConst(value))
        }
        (Ty::FloatConst(a), Ty::FloatConst(b)) => float_fold(op, *a, *b),
        (Ty::IntConst(a), Ty::FloatConst(b)) => float_fold(op, *a as f64, *b),
        (Ty::FloatConst(a), Ty::IntConst(b)) => float_fold(op, *a, *b as f64),
        _ => None,
    }
}

/// An untyped shift is the mathematical one: the count has to be a whole
/// number the machine can name, and a count beyond the width of an untyped
/// constant is no constant at all, so it falls through to the typed path.
fn shift_count_of(count: i128) -> Option<u32> {
    u32::try_from(count).ok()
}

fn float_fold(op: BinaryOp, a: f64, b: f64) -> Option<Ty> {
    if op.is_comparison() {
        return Some(Ty::Bool);
    }
    let value = match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        BinaryOp::Div => a / b,
        BinaryOp::Mod => a % b,
        _ => return None,
    };
    Some(Ty::FloatConst(value))
}

/// Do two `fn` shapes answer to one another? Every parameter and the answer
/// must be the same type, and what neither side knows the other does not
/// contradict.
fn shapes_agree(got: &Ty, want: &Ty) -> bool {
    let (
        Ty::Function {
            params: mine,
            result: mine_answer,
        },
        Ty::Function {
            params: theirs,
            result: their_answer,
        },
    ) = (got, want)
    else {
        return false;
    };
    mine.len() == theirs.len()
        && mine
            .iter()
            .zip(theirs)
            .all(|(given, asked)| asked.same(given) || given.same(asked))
        && their_answer.same(mine_answer)
}

/// A checker's type spelled as source: how to write down a type the program
/// left unwritten. A type the source has no words for — an array whose
/// length the checker never learned, a something — is not written there.
fn written_as(ty: &Ty, span: Span) -> Option<Type> {
    let named = |name: &str| Type::Named {
        name: name.to_string(),
        args: Vec::new(),
        span,
    };
    Some(match ty {
        Ty::Bool => named("bool"),
        Ty::C(kind) => named(kind.spelled()),
        Ty::I8 => named("i8"),
        Ty::I16 => named("i16"),
        Ty::I32 => named("i32"),
        Ty::I64 => named("i64"),
        Ty::U8 => named("u8"),
        Ty::U16 => named("u16"),
        Ty::U32 => named("u32"),
        Ty::U64 => named("u64"),
        Ty::CLongDouble => named("c_long_double"),
        Ty::F32 => named("f32"),
        Ty::F64 => named("f64"),
        Ty::Str => named("string"),
        Ty::Ptr => named("rawptr"),
        Ty::Never => named("never"),
        Ty::IntConst(_) => named("i32"),
        Ty::FloatConst(_) => named("f64"),
        Ty::Param { name, .. } => named(name),
        Ty::Struct(name) => named(name),
        Ty::Targeted(target) => Type::Pointer {
            pointee: Box::new(written_as(target, span)?),
            span,
        },
        Ty::Slice(element) => Type::Slice {
            element: Box::new(written_as(element, span)?),
            span,
        },
        Ty::Tuple(elements) => Type::Tuple {
            elements: elements
                .iter()
                .map(|element| written_as(element, span))
                .collect::<Option<Vec<_>>>()?,
            span,
        },
        Ty::Enum { name, args } | Ty::Instance { name, args } => Type::Named {
            name: name.clone(),
            args: args
                .iter()
                .map(|arg| written_as(arg, span))
                .collect::<Option<Vec<_>>>()?,
            span,
        },
        Ty::Function { params, result } => Type::Function {
            params: params
                .iter()
                .map(|param| written_as(param, span))
                .collect::<Option<Vec<_>>>()?,
            return_ty: if **result == Ty::Unit {
                None
            } else {
                Some(Box::new(written_as(result, span)?))
            },
            span,
        },
        Ty::Unit | Ty::Array(_) | Ty::Opaque | Ty::Infer | Ty::Unwritten(_) => return None,
    })
}

/// Whether a function leaves anything unwritten that a use can answer: a
/// parameter without a type, or an answer the slot may name.
fn left_unwritten(function: &dux_ast::FnDecl) -> bool {
    function
        .params
        .iter()
        .any(|param| matches!(param.ty, Type::Infer { .. }))
}

/// The name a place expression is rooted in: `unit.min.x` is rooted in
/// `unit`, so a `const` record keeps its fields frozen too.
/// The two bounds of `[a..b]`, either of which may be missing.
fn range_bounds(index: &Expr) -> Vec<&Expr> {
    match index {
        Expr::Range { start, end, .. } => start
            .iter()
            .chain(end.iter())
            .map(|bound| &**bound)
            .collect(),
        _ => Vec::new(),
    }
}

/// How a place is written, so a diagnostic can name it: `point.tag`,
/// `rows[..]`, `*p`. An index is not repeated: the checker has no source to
/// read it from.
fn place_said(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident { name, .. } => Some(name.clone()),
        Expr::Paren { inner, .. } => place_said(inner),
        Expr::NamedArg { value, .. } => place_said(value),
        Expr::Field { base, name, .. } => Some(format!("{}.{}", place_said(base)?, name.name)),
        Expr::Index { base, .. } => Some(format!("{}[..]", place_said(base)?)),
        Expr::Unary {
            op: UnaryOp::Load,
            operand,
            ..
        } => Some(format!("*{}", place_said(operand)?)),
        _ => None,
    }
}

fn place_root(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident { name, .. } => Some(name.clone()),
        Expr::Paren { inner, .. } => place_root(inner),
        Expr::NamedArg { value, .. } => place_root(value),
        Expr::Field { base, .. } | Expr::Index { base, .. } => place_root(base),
        _ => None,
    }
}

fn symbol(op: BinaryOp) -> &'static str {
    op.symbol()
}

/// What an operator does, said the way a person would say it: `cannot subtract
/// `Time` from `Time`` rather than a wall of trait names. The trait still gets
/// its say, in the note that follows.
fn operator_words(symbol: &str, left: &str, right: Option<String>) -> String {
    let said = match right.as_deref() {
        Some(right) => match symbol {
            "+" => format!("cannot add `{right}` to `{left}`"),
            "-" => format!("cannot subtract `{right}` from `{left}`"),
            "*" => format!("cannot multiply `{left}` by `{right}`"),
            "/" => format!("cannot divide `{left}` by `{right}`"),
            "%" => format!("cannot take the remainder of `{left}` by `{right}`"),
            "<" | "<=" | ">" | ">=" => format!("cannot compare `{left}` with `{right}`"),
            "==" | "!=" => format!("cannot say whether `{left}` equals `{right}`"),
            "&" => format!("cannot join the bits of `{left}` and `{right}`"),
            "|" => format!("cannot join the bits of `{left}` and `{right}`"),
            "^" => format!("cannot join the bits of `{left}` and `{right}`"),
            "<<" | ">>" => format!("cannot step `{left}` by `{right}` with `{symbol}`"),
            _ => format!("there is no `{symbol}` between `{left}` and `{right}`"),
        },
        None => format!("there is no `{symbol}` on `{left}` values"),
    };
    said
}

/// Check one program whose names have already resolved. Silence is the
/// correct output for anything the checker cannot prove wrong yet. Where the
/// program left a `fn`'s types or a binding's width unwritten and the checker
/// could see them, it writes them down: what the rest of the build reads is
/// the program as it now stands.
pub fn check(program: &mut Program) -> Vec<Diagnostic> {
    let (diagnostics, fills, notes) = Checker::new(&*program).run();
    for (_, fill) in fills {
        let Some(function) = program.function_named_mut(&fill.named) else {
            continue;
        };
        for (parameter, ty) in function.params.iter_mut().zip(&fill.params) {
            if matches!(ty, Type::Infer { .. }) {
                continue;
            }
            parameter.ty = ty.clone();
        }
        if !matches!(fill.return_ty, Some(Type::Infer { .. })) {
            function.return_ty = fill.return_ty.clone();
        }
    }
    for note in notes {
        let Some(spelled) = written_as(&note.ty, note.span) else {
            continue;
        };
        let Some(function) = program.function_named_mut(&note.function) else {
            continue;
        };
        write_the_width(&mut function.body.stmts, &note.name, note.span, spelled);
    }
    diagnostics
}

/// Write an answered width into the binding it answers, wherever that binding
/// stands in a function body.
fn write_the_width(stmts: &mut [Stmt], name: &str, span: Span, spelled: Type) {
    for stmt in stmts.iter_mut() {
        match stmt {
            Stmt::Binding {
                name: bound,
                ty,
                span: here,
                ..
            } => {
                if *here == span && bound.name == name && ty.is_none() {
                    *ty = Some(spelled.clone());
                }
            }
            Stmt::Defer { stmt: inner, .. } => {
                write_the_width(std::slice::from_mut(inner), name, span, spelled.clone());
            }
            Stmt::Block { block, .. } => {
                write_the_width(&mut block.stmts, name, span, spelled.clone());
            }
            Stmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                write_the_width(&mut then_branch.stmts, name, span, spelled.clone());
                if let Some(other) = else_branch {
                    write_the_width(std::slice::from_mut(other), name, span, spelled.clone());
                }
            }
            Stmt::Loop { body, .. } => {
                write_the_width(&mut body.stmts, name, span, spelled.clone());
            }
            Stmt::For { kind, body, .. } => {
                if let ForKind::ThreeClause { init, step, .. } = kind {
                    write_the_width(std::slice::from_mut(init), name, span, spelled.clone());
                    write_the_width(std::slice::from_mut(step), name, span, spelled.clone());
                }
                write_the_width(&mut body.stmts, name, span, spelled.clone());
            }
            Stmt::Match { arms, .. } => {
                for arm in arms.iter_mut() {
                    if let dux_ast::MatchBody::Block(block) = &mut arm.body {
                        write_the_width(&mut block.stmts, name, span, spelled.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether the failure `?` holds carries a reason of its own.
#[derive(Clone, Copy)]
enum FailureKind {
    Carries,
    Silent,
}

/// Whether a sum type spelled this way is the `Option` the universe predeclares.
fn an_option(name: &str) -> bool {
    name == "Option" || name.ends_with("::Option")
}

/// Whether a sum type spelled this way is the `Result` the universe
/// predeclares: a failure with a reason, which is not the same as nothing.
fn a_result(name: &str) -> bool {
    name == "Result" || name.ends_with("::Result")
}

/// Where a place being written to walks through a `.?`, which answers with a
/// value: the mark is said, because that is where the place was lost.
fn walks_a_chain(target: &Expr) -> Option<Span> {
    match target {
        Expr::Chain { span, .. } => Some(*span),
        Expr::Field { base, .. } | Expr::Member { base, .. } | Expr::Index { base, .. } => {
            walks_a_chain(base)
        }
        Expr::Paren { inner, .. } => walks_a_chain(inner),
        Expr::Unary { operand, .. } => walks_a_chain(operand),
        _ => None,
    }
}
