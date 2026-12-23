# Overloading for Dux — a proposal (D40 decided for O1)

Status: **O1 (operator overloading) is decided in and logged as DESIGN
D40 — see §3.0 for the
owner's four rulings.** The prerequisite — traits that carry type
arguments (`Add<Rhs, Out>`), with coherence keyed on the arguments — is
**implemented**: the checker binds a trait's parameters to an `impl`'s
arguments, codegen names each `impl`'s functions by them
(`Vec3.Mul.f32.Vec3.mul`), and the refusals are pinned (`E0302` with
arguments, `E0307` for a wrong count, `E0303` where one type answers one
trait two ways and a dot-call cannot choose). The operator traits are
declared in `std.prelude` and the lattice→trait fall-through (§3.1) is
written: the lattice answers first, and a record or sum type that asks
an operator reaches its trait — selection by (Self, Rhs) at the call,
untyped literals pouring into a numeric `Rhs` and refused with `E0403`
when two `impl`s could answer, `E0401` when none does. `Eq` answers
`==`/`!=` and `Ord` the ordering ladder (ruling 2: an `impl Eq` is how
a type says what equality means), unary `-`/`~` reach `Neg`/`Not`, and
the compound forms step through the same door. O2 and O3 remain
proposals.
Dux today says no to overloading in two places and the sentences are
deliberate:

- DESIGN §4.7: "`fn name(a: T, b: U) -> R`; **no overloading**, no default
  arguments". A second definition of the same name in the same scope is
  `E0111` (duplicate definition).
- D30 and `docs/traits.md` §6.7: operators are **compiler-owned**. `+` is
  the lattice the checker hands out, and `Add`/`PartialEq`-style operator
  traits are explicitly out of the trait system.

This document reopens both rulings, separates them (they are independent
decisions wearing one word), and states what each would cost. It assumes
traits T1–T5 are in, as `docs/traits.md` describes; if traits do not land,
only §4 (function overloading) is live and §5 collapses.

References: DESIGN §3.2 (surface table), §4.6 (generics, D22), §4.7
(functions), §5 (C interop, ABI honesty), D10 (hidden context), D22,
D30 (operators), D38 (definitions carry bodies), D39 (traits, if decided);
`docs/traits.md` §6.7; `docs/stdlib.md` R-names (the library's answer to
overloading today is a distinct name per job).

---

## 1. What "overloading" would mean here

Three separable features, in increasing blast radius:

| # | feature | spelled | today |
|---|---|---|---|
| O1 | **Operator overloading** — user types answer `+`, `==`, `<`, … | a type implements an operator trait; the operator itself keeps its spelling and precedence | `+` on a `Vec3` is `E0201`; the library says `v.add(w)` |
| O2 | **Overloading by argument type** — one name, several signatures, distinguished by the arguments | `fn parse(s: string) -> int` and `fn parse(b: []u8) -> int` side by side | `E0111` at the second `fn parse` |
| O3 | **Overloading by arity / default arguments** | `fn window(w, h)` and `fn window(w, h, flags)`; `fn log(m, level = .Info)` | `E0112` (wrong number of arguments) |

They share machinery (a name means a *set* of candidates; a call *selects*
one), but each has its own cost and its own objection. The owner may want
any subset; §9 recommends O1 + O2-restricted, and no O3.

### 1.1 Why anyone would want it

- **Math on game types.** A vector/matrix/color library is the stated user
  of this language. `pos + vel * dt` versus `pos.add(vel.mul(dt))` is the
  single strongest argument, and it is O1 alone — no new call syntax, just
  operators reaching user types.
- **The library's naming tax.** `docs/stdlib.md` §names explicitly refuses
  overloading, so the stdlib pays in names: `parse_int`, `parse_radix`,
  `to_string_lossy`, `str_eq`, two merge bodies in `sort`. Most of those
  earn their names on *meaning* grounds, but `str_eq` versus `==` is pure
  overloading tax.
- **Symmetry with what already works.** Method calls already "overload"
  across types (`Point.len()` and `Circle.len()` are unrelated fns), and
  traits dispatch a method name on `Self`. The one place a name is still
  forced to be unique is a plain `fn` in a package — the most common thing
  a user writes.

### 1.2 Why the answer may still be no

- Rust, Odin, and Go — the three languages dux is shaped against — all say
  no to O2. Fifteen years of Rust have not produced a push to add it; the
  trait system absorbs the need (one `fn parse<S: Into<string>>`, or one
  trait with impls for each argument type). If O2 is added *after* traits,
  it sits alongside the trait solution and both must stay good.
- Overload resolution is where C++'s diagnostic reputation was earned.
  Dux's entire error story is "the message names the line you wrote"; a
  resolver that says *none of 7 candidates matched, for 7 different
  reasons* attacks exactly that.
- Dux is small on purpose (§1.1 non-goals). Every page of §4 below is a
  page of the spec that did not exist yesterday.

---

## 2. Requirements (for whichever subset ships)

R1. **Resolution never depends on declaration order or file layout.** Two
    candidates in one package resolve identically whether declared in the
    same file, in two files of the same package, or one imported. No C++
    argument-dependent lookup; candidates come only from the visible name.

R2. **A call that resolves has one candidate that is *better* than all
    others for the actual arguments.** The resolver never "picks the
    first match"; ambiguity is a compile error (`E04xx`), not a rule of
    style. This is what keeps the feature from becoming an ABI lottery.

R3. **Implicit conversion participates exactly once.** DESIGN §4.1 allows
    implicit conversion only when provably lossless. Overload selection may
    *use* that lattice (an `i16` argument may be taken by an `i32`
    parameter) but must not widen the lattice or make lossy conversion
    reachable through selection. `f(i64)` called with an `i32` works;
    `f(f64)` called with an `i64` does not, with or without overloads.

R4. **Diagnostics beat convenience.** When no candidate matches, the error
    names the call and each candidate with its one reason (per DESIGN §7:
    one error, one fix). This is a hard requirement on the *message
    format*, not the feature; if it cannot be met, the feature does not
    ship.

R5. **C interop is untouched.** `extern "C"` declarations and
    `c_import` namespaces are never overloaded — C has nothing to overload
    — and no overload may be exported to C by its bare name. A mangled dux
    symbol must never collide with a plausible C symbol (see §6.3).

R6. **The hidden context (D10) is invisible to resolution.** Two overloads
    that differ only in whether they allocate — and so differ in the hidden
    `context` tail parameter — are the *same signature* for selection
    purposes and are refused (`E0402`). A user must never be able to write
    a call that silently changes allocators.

R7. **Generic and overloaded names stay legible.** `max<T>` with overloads,
    call-site inference, and the "in instantiation of …" note of §4.6 must
    all still read as one story. Explicit turbofish selects the overload
    whose type parameters match; it never bypasses ambiguity.

R8. **`duxc check` cost stays linear in practice.** Candidate sets are
    small; the resolver must not re-typecheck bodies to rank candidates.
    Ranking reads signatures only.

---

## 3. O1 — operator overloading (via traits)

### 3.0 The owner's rulings (recorded 2026-07-29)

Four questions were put; the answers are law:

1. **Operand and result types are free ("loose", Q1=B).** An operator
   trait carries the right-hand type and the result type as parameters,
   and one type may answer the same operator several ways:
   `impl Mul<Vec3, f32> for Vec3` is the dot product and
   `impl Mul<f32, Vec3> for Vec3` is scaling, both for the same `Vec3`.
   `pos + vel * dt` is the target spelling, not `pos.add(vel.scale(dt))`.
   Consequence: the checker must *select* an impl per operator call from
   the (left type, right type) pair, which is new machinery — see §3.1a.
2. **A user `impl Eq` wins (Q2=A).** Where a type answers `Eq`, `==` and
   `!=` are that `same`, even for a plain struct the lattice would have
   compared field by field. The library's rules (D35's voice) must say
   plainly that `==` on such a type is whatever `same` says it is.
3. **Bitwise operators are in (Q3=B).** `& | ^ << >> ~` join the table.
   D30's lattice still answers whole numbers first and unchanged; a user
   impl widens the domain, never the semantics.
4. **Method names are lowercase verbs, the parameter is `rhs`** —
   `fn add(self, rhs: Rhs) -> Out`, `fn same(self, rhs: Self) -> bool`
   stands where `Eq.same`'s existing spelling does. Trait names are
   types and stay Pascal: `Add Sub Mul Div Rem Eq Ord BitAnd BitOr
   BitXor Shl Shr Not Neg`.

### 3.1 Shape

Keep operators as syntax (table §3.2 unchanged: spellings, precedence,
D30's tight-binding ladder) and make each operator mean a *named trait
call* when the compiler-owned lattice does not answer. The lattice stays
first: `+` on integers is still checked and lowered by the compiler, fast,
and unmangleable by users. Traits only extend the domain of each operator
to types that implement the right trait.

| operator | trait | method | notes |
|---|---|---|---|
| `+ - * / %` | `Add<Rhs, Out>` `Sub` `Mul` `Div` `Rem` | `fn add(self, rhs: Rhs) -> Out` | one impl per (Self, Rhs); `Out` rides in the trait arguments (no associated types, per `docs/traits.md`) |
| `== !=` | `Eq` (already in `std.prelude`) | `Eq.same` | a user `impl Eq` **replaces** the lattice's structural equality for that type (ruling 2) |
| `< <= > >=` | `Ord` (already in) | `Ord.less` | `sort`/`search` already ask for `Ord`; `impl Ord` hands `<` to the same method |
| `& \| ^ << >> ~` | `BitAnd<Rhs, Out>` `BitOr` `BitXor` `Shl` `Shr`, `Not` | `fn bit_and(self, rhs: Rhs) -> Out`, `fn not(self) -> Self` | ruling 3; the lattice answers whole numbers first and untouched (`&` on a float stays refused) |
| unary `-` | `Neg` | `fn neg(self) -> Self` | out type fixed to `Self`: there is no sensible `-Vec3 -> f32` |

`bool` belongs to the lattice for one pair of operators: `==` and `!=` between
two `bool` values are checked and lowered by the compiler, and `Eq` is never
looked for. That is what lets the prelude's `impl Eq for bool` say
`return self == other` — the compiler's own comparison answers first, so the
`impl` does not call itself. `<` and `&` on a `bool` stay refused.

Rewriting: `a + b` where the lattice refuses lowers to `Add.add(a, b)` and
is checked as a trait call; everything a trait call does (bound
satisfaction `E0300`-style, monomorphised direct call in codegen) already
exists from traits T3/T4. No vtables, no `dyn`, no dispatch cost.

### 3.1a What ruling 1 costs: selection

Ruling 1 buys `vel * 2.0` at the price the §4.2 selection algorithm
*would* have cost, in miniature — but in a much kinder setting:

- The candidate set is **one trait's impls for one Self type** — at most
  a handful, always found by key, never a name search across packages.
- The left type is known and fixed; only the (Rhs, Out) pair is chosen.
  **Selection key is (Self, Rhs).** An `impl Mul<Vec3, f32> for Vec3` and
  an `impl Mul<Vec3, f64> for Vec3` would both answer `Vec3 * Vec3` with
  different results: that pair is refused at definition (one impl per
  (trait, Self, Rhs) — coherence, `E0402`), so *no call can be
  ambiguous*. Out is not an input to selection; it is whatever the found
  impl declares. R2 holds by construction, not by a ranking pass.
- Untyped literals stay the sharp edge, but narrower: `vel * 2` with
  `Mul<f32, Vec3>` and `Mul<i32, Vec3>` impls is refused (`E0403`) until
  written `2.0` or with `as`. A literal picks an impl only when exactly
  one fits.

### 3.2 Tradeoffs

*For:*
- The vector-math argument (§1.1) is entirely this feature.
- Zero new call syntax; the surface grammar does not change. The
  `docs/traits.md` objection ("operators stay compiler-owned") is
  satisfied: the compiler still owns spelling, precedence, lattice, and
  semantics; a user adds a domain, not a meaning.
- `Eq`/`Ord` impls get `==`/`<` for free, which makes the traits real
  ergonomically instead of ceremony — `Point` with `impl Ord` sorts *and*
  compares with `<`.

*Against:*
- D30 was "decided (xudlib prerequisite L-1)". Widening the domain of `<`
  means the checker's "tighter than comparisons" story must be re-pinned
  for user types — every D30 fixture gets a user-type sibling.
- Operator *semantics* become user semantics. `a % b` that is not a
  remainder, `a + b` that mutates `a` (possible: `self` by value is a
  copy, but `self: *T` receivers…). The honest mitigation is that dux
  cannot check intent in any case — `fn add(self, rhs: Self)` already can;
  the trait table should simply require `self` by value, which removes the
  mutation story entirely.
- The lattice-first rule means `1 + 1.0` behaves by lattice and `v + v2`
  by trait, and the boundary must be documented once and never surprise.
  (It does not: the lattice never reaches a user type.)

### 3.3 What stays out

No user-defined operators (`a <> b`), no conversions via `as`
(`From`/`Into`-style stays named: `as` is provably-lossless only, per
§4.1), no assignment-operator overloading (`x += y` rewrites to `Add.add`
and moves; no `AddAssign` — with by-value `self` there is nothing to gain),
no `[]`, `()`, `.` overloads, and no operator impls for built-in scalars
or `string` — the lattice and the prelude own those, and an `impl Add<f32,
bool> for i32` would be a lie the checker has no way to see through.

---

## 4. O2 — function overloading by argument type

### 4.1 Shape

A name in a package scope binds a *set* of function candidates. Same rule
inside an `impl` (a type may answer `fn dist(self, p: Point)` and
`fn dist(self, p: Vec3)`) and for trait-free inherent methods. A trait
method is *not* overloaded per impl: a trait declares one signature;
different types answering it is dispatch, not overloading.

```
fn radius(c: Circle) -> f32 { … }
fn radius(s: Sphere) -> f32 { … }     // fine even today across types

fn to_text(v: i64)    -> string { … } // a package-scope overloading pair
fn to_text(v: string) -> string { … } // E0111 today, legal tomorrow
```

### 4.2 Selection algorithm (signatures only, per R8)

1. **Visible-name set.** Collect the candidates the name means at this
   scope (one definition or none, or the whole overload set of the
   package/package; no ADL). Filter by arity first; arity mismatch is the
   only cheap reject and keeps messages short.
2. **Applicability.** A candidate is *applicable* if each argument type is
   the parameter type or implicitly convertible to it through the §4.1
   lattice (R3). Untyped literals (Rust-style integer/float literal
   types) are applicable to every literal type they fit.
3. **Specificity ordering.** Candidate A beats B if A is applicable and
   every conversion A needs is a *subset* (identity beats any lift) of
   what B needs, position by position, with at least one strict. This is
   the standard "at least as good everywhere, better somewhere" rule; it
   is total enough for two-candidate cases and honest for the rest.
4. **No unique winner ⇒ `E0403` ambiguity**, listing both candidates.
   No tie-break by declaration order, ever (R2).

**Untyped literals are the sharp edge.** `to_text(42)` with `f(i64)` and
`f(f64)` candidates: `42` fits both — is `i64` more specific than `f64`?
Options, in order of preference:

| rule | says | cost |
|---|---|---|
| literal default type | an untyped integer literal defaults to `int` when nothing else forces it; only *defaulting* candidates then compare | C++-adjacent; a call's meaning changes when an overload is added |
| ambiguity always | `to_text(42)` is `E0403` until written `to_text(42i64)` or `to_text(42 as i64)` | honest, annoying; `f(0)` against `f(i32)`/`f(i64)` stops compiling when someone adds nothing wrong |
| exact-fit-only for literals | an untyped literal matches only parameters of a type the literal pours into *without* any lift, and `int`-shaped targets win | small and mostly what people mean; needs the spec sentence to be airtight |

This document prefers *exact-fit with `int` preferred among exact integer
fits*, and flags the choice as Q1.

### 4.3 Interactions that must be answered

- **Generics.** A generic candidate and a concrete candidate both apply:
  concrete wins (monomorphisation would instantiate the generic to the
  same signature anyway — refusing that duplicate is `E0402`). Two
  generic candidates whose instantiations would collide after
  substitution are refused at definition (signature collision after
  erasure of parameter names). Turbofish picks by type parameters first,
  then selects within.
- **Function pointers.** `&f` of an overloaded name needs the expected
  type to pick; `let g: fn(i64) -> string = &to_text;` resolves against
  the signature; bare `&to_text` with no expectation is `E0404`.
  No change to the function-pointer type itself.
- **Methods and receivers.** Receiver type participates in the first
  position (`v.dist(p)` already dispatches on the receiver's type;
  overloading adds parameter types after it). `self` vs `self: *T`
  receivers of the same method name on the same type are refused —
  auto-address-taking (§4.7) would make the call site ambiguous by
  mutability alone, which is too subtle for R4's message quality.
- **`when` and `const N: usize`** (§4.6): no interaction; those live
  inside one signature, not between candidates.
- **Visibility and import:** importing `m.to_text` imports the whole set
  (R1); import-vs-import clashes of two *sets* are refused unless the
  user disambiguates with a qualified call.
- **LSP:** hover and completion already resolve names; every overload
  renders as its own signature, and goto-definition on a call goes to the
  *selected* candidate. This is a feature of the resolver leaking into
  tooling; budget for it.

### 4.4 Tradeoffs

*For:* one name for one job across argument types; the stdlib can retire
`str_eq`-style tax where the job truly is the same (but see *against*).

*Against:*
- **Traits already solve most of it.** `fn to_text<T: Show>(v: T)` or
  `fn concat<S: AsText>(a: S, b: S)` cover the honest cases — same
  behavior, any of several types. What O2 adds on top is the *dishonest*
  case: same name, *different behavior* per type, which is exactly the
  thing reviewers fight in C++. If traits land, the honest need is
  smaller than it looks.
- Error-message surface (R4). `E0112`/`E0201` grow from "this argument is
  this, wanted that" to "no candidate matched". Budget: every message
  names the call, each candidate, and one reason per candidate. That is
  a new message-design exercise with no precedent in the current table.
- Every existing `E0111` guardrail disappears for fns: today a typo'd
  duplicate definition is caught; tomorrow it is a second overload that
  silently shadows nothing but surprises everyone. (Refusing only *exact*
  duplicate signatures, so a genuine typo after a rename still trips
  `E0111`.)
- Resolution order, turbofish, `&f` — the surface area of §4.3 is ~every
  feature of §4.7 at once. This is the "small language" tax.

### 4.5 The middle door (cheap O2)

If the owner wants one name for one job but not C++'s resolver: restrict
O2 to **exact type match only** — an argument must be exactly the
parameter type (untyped literals pour in as today; implicit conversion is
*not* consulted during selection, only after selection fails the call is
`E0200` with the existing "write `as`" message). The algorithm becomes
hash-lookup on the signature tuple; ambiguity is *decidable at definition*
by an exact-signature collision check and can never appear at a call
site. This keeps R2–R4 trivially true, kills the literal problem (§4.2)
entirely, and costs the ability to call `f(i64)` with an `i32` — which in
a systems language, where argument types are written deliberately, is a
small loss. **If O2 ships at all, this document recommends the middle
door.**

---

## 5. O3 — arity overloading / default arguments

Out of scope for this proposal and recommended against, on record:

- Arity overloading is O2 with the ambiguity-free part (type) and kept
  the ambiguous part (a two-argument call to `f(T)` *and* `f(T, U)` with
  defaults — C++ resolves this by rule but readers resolve it by memory).
- Default arguments are expression-evaluated-in-someone-else's-order
  hazards (C++ default args cannot see earlier params' effects without
  care), bloat every call site's view of the signature, and are 90%
  substitutable by one-argument wrappers, which the language already
  allows.
- Optional *parameters* already have a language-shaped answer on the way:
  if `Option<T>` arguments read fine (`fn f(w: Option<i32>)`), use
  `.none` explicitly. Explicit is the house style (D35's voice).

If someone reopens this, reopen it as default arguments *only* (which is
really just sugar for wrappers, arity never overloads) and as its own
D-number.

---

## 6. Cross-cutting mechanics

### 6.1 AST / parser (cheap)

`Decl::Fn` is already a list per package; the parser does not change for
O1, and barely for O2 (nothing — overloading is a resolve/checker
property, not a grammar one). Reserve nothing; `fn` is already a keyword.

### 6.2 Resolve / checker (the cost)

- `resolve`: name → `Vec<FnId>` instead of `FnId` for `fn`-namespace
  names; definition-time collision check (exact-signature duplicates are
  `E0111`-successor, and in middle-door O2 *all* ambiguity dies here).
- `hir::ty`: call checking becomes select-then-check. The current
  single-candidate path (unify args against one signature) grows a loop
  and a ranking pass; every existing message stays reachable because a
  one-candidate set degrades to exactly today's code path. That
  degradation property is the cheapest insurance against the fixture
  wave.
- O1 is *nearly free* on top of traits: `binop` falls through from the
  lattice to a named trait method; the checker already knows how to
  check trait calls after T3.

### 6.3 Codegen (moderate)

- Every dux-defined symbol already gets an emitted name; overloads need
  the name to be distinct. Scheme: `package.fn_name#<tag>` where `<tag>`
  is a deterministic hash/encoding of the parameter types (the trait
  instance key scheme `Type.Trait.method` from traits T4 shows the
  pattern). Names beginning with `dux.` or containing `#` cannot collide
  with any C identifier, satisfying R5 — and `extern "C"` declarations
  and `#[export]` targets keep their bare names because they are never
  candidates in an overload set.
- O1 emits nothing new: an operator rewrite is an ordinary trait-method
  call, monomorphised, direct.

### 6.4 New diagnostics

| code | condition |
|---|---|
| `E0400` | duplicate definition: same name *and* exact signature (the surviving half of `E0111`) |
| `E0401` | operator on a type that does not implement the operator's trait (replaces today's `E0201` at the lattice's edge) |
| `E0402` | two candidates that collide after substitution / differ only in the hidden context (R6, §4.3) |
| `E0403` | ambiguous call: no unique most-specific candidate (impossible under middle-door O2 — reserved anyway) |
| `E0404` | `&name` of an overloaded name without an expected type |

Each gets a `docs/diagnostics/E04xx.md` and negative fixtures per
DESIGN §8.

---

## 7. Comparison with other languages

| language | O1 operators | O2 functions | what dux should take from it |
|---|---|---|---|
| C++ | yes | yes, full lattice | the cautionary tale: ambiguity at a distance, ADL, diagnostic hell. The thing to design *against* |
| Rust | yes (`Add` etc., `impl Add<…> for …`) | no; traits + generics instead | O1's shape — operator *traits*, out-type free (`Self` → any), `std::ops` is just a library — and Rust's experience that one-name-many-signals is handled by `From`/`Into`/generics, not overloading |
| Odin | yes (`+<` on distinct operator *names*) | **yes**, by exact-ish distinct param types | the closest precedent for O2: Odin's overloading is signature-keyed, no conversion dance, and it works because Odin's implicit-conversion rules are as strict as dux's |
| Zig | no (no user types for operators at all) | no (`comptime` params instead) | the small-language baseline dux currently matches |
| Go | no | no | the counterexample everyone cites; note Go also has no generics (until recently) and no operators on user types — dux is not Go-shaped |

Odin matters most: it is the only one of the five with dux-like conversion
strictness *and* shipping function overloading, and the middle door of
§4.5 is effectively "Odin-style overloading".

---

## 8. Work required

**Done (the prerequisite, before S1):** traits carry type arguments
through the checker and the whole-program coherence pass; `impl`s bind
their trait's parameters and are keyed, for coherence and for codegen
symbols, by (trait, Self, arguments). `E0307` refuses an `impl` that
gives its trait the wrong number of arguments and a generic `impl` that
answers a parameterised trait; `E0302` now counts arguments; `E0303`
covers a dot-call one trait answers two ways. Fixtures:
`trait_arguments` (runs), and `trait_impl_missing_arguments`,
`trait_impl_extra_arguments`, `trait_impl_generic_arguments`,
`trait_impl_arguments_twice`, `trait_arguments_ambiguous` (refusals).
Operator traits and the fall-through are in: S1 and the running parts
of S2 have landed. `std.prelude` declares `Add<Rhs, Out>`…`Neg`; the
checker falls through lattice→trait for records and sum types, selects
by (Self, Rhs), pours untyped literals and refuses an ambiguous pour
(`E0403`) or an unanswered ask (`E0401`); codegen builds the call —
monomorphised through the trait-method path, no vtable. `Eq` answers
`==`/`!=`, `Ord` the ordering ladder through `less` (with the operands
traded and the answer turned for `>`/`<=`/`>=`), unary `-`/`~` reach
`Neg`/`Not`, and every compound form steps through the same rewrite.
Fixtures: `operator_overloads` (a `Vec2` multiplied two ways, a `Suit`
that says what equal means), `operator_compound_assign`, and the
refusals `operator_without_impl`, `operator_literal_ambiguous`,
`operator_wrong_arguments`, `unary_without_impl`. The decision is logged
as D40 in DESIGN, §3.2 carries the surface row, §4.7 says what it always
meant now that operators have a second door, `example/overloads/overloads.dux` is
the review sample pinned in both builds, and `docs/stdlib.md` R10 says
where the words and where the symbols live. There is no `str_eq` in
`std/` to retire; the two bodies of `sort` are D35's two deliberate
shapes and stay.

One commit per step, tests per step, each independently shippable.
Sizes: S ≤ ~300 lines of compiler+tests, M ≈ 300–800, L > 800. Depends on
traits T3/T4 being in.

| # | step | crates, files | size |
|---|---|---|---|
| S1 | Operator-trait declarations in `std.prelude` (`Add<Rhs, Out>`…`Neg`), checker fall-through lattice→selection→trait call, `E0401`; selection keyed (trait, Self, Rhs) with definition-time `E0402` (one impl per key) and the literal rule of §3.1a | `dux_hir` (resolve, ty), `std/prelude.dux` | L |
| S2 | Codegen of rewritten operator calls (uses trait call path verbatim; impl symbols carry the Rhs/Out tag), compound forms (`+=` … `>>=`) rewrite through the same door; `Eq`-override of structural `==` (ruling 2) with its fixtures; D30 fixture siblings for a user `Vec3` and a user bitset | `dux_codegen`, `tests/e2e` | M |
| S3 | Resolve: `fn`-namespace name → candidate set, definition-time exact-signature check (`E0400`, `E0402`), import sets, visibility; single-candidate degradation keeps every existing message byte-identical | `dux_hir/src/resolve.rs` | M |
| S4 | Checker: call selection. **Middle-door O2** (exact match, literals pour, no lattice walk): selection + `E0404`; then, *only if full O2 is decided*, the ranking pass, literal rule (Q1), and `E0403` | `dux_hir/src/ty.rs` | S (door) / L (full) |
| S5 | Codegen: distinct emitted names (`name#<tag>` scheme of §6.3), export/extern never mangled; LSP per-candidate hover/complete/goto | `dux_codegen`, `dux_lsp` | M |
| S6 | Docs & examples: DESIGN §4.7 sentence replaced by D40, §3.2 table note for O1, grammar untouched; `example/overloads/overloads.dux`; `docs/stdlib.md` re-armed on the naming rule; stdlib retires `str_eq` to `==` and merges `sort`'s two bodies if O1 is in | `DESIGN.md`, `example/`, `docs/`, `std/` | M |

Full-lattice O2 (if ever) is its own milestone after S4-door, dominated by
the literal rule and the message-design work of R4.

---

## 9. Recommendation

**O1 is decided in (§3.0). Of what remains: maybe O2-door, no O3.**

- **O1 (operator traits)** is the feature the language's own users need
  first — game math — and the one the architecture is already holding a
  seat for: operators keep D30's lattice as the fast path, traits supply
  the domain, codegen reuses the trait call path wholesale. It is small,
  reversible, and it makes `impl Ord`/`impl Eq` pay for themselves.
- **O2 middle door (§4.5)** is acceptable if the owner wants one-name-one
  job now: exact-signature selection means *all* ambiguity dies at
  definition time, all resolution errors are today's errors, and the
  resolver is a hash lookup. Full-lattice O2 should wait until traits
  have shipped and the honest cases (which traits cover) have visibly
  failed to cover something.
- **O3** is out, with the reasons on record so it stays out.

---

## 10. Questions for the owner — O1 answered, O2 open

The four O1 questions were put to the owner and answered 2026-07-29;
the rulings are §3.0 and are not open. What remains:

1. **O2 and O3.** The recommendation (§9) stands awaiting a ruling:
   middle-door O2 as D41, or nothing; O3 stays out on record.
2. **Literal rule, if full O2 ever ships.** Untyped literal against two
   exact-fit integer candidates — prefer `int`, or ambiguity? (The
   operator rule of §3.1a — refuse until written out — is the precedent
   the owner has already set by choosing ruling 1's narrow form.)
3. **D-number.** O1 ships as D40; O2-door would be its own D41 if ever
   ruled.
