# Traits for Dux — a proposal (D39 candidate)

Status: **T1–T4 of §8 are implemented, and most of T5. The decision (D39) is
still the owner's.** `trait`, `impl Trait for Type`, `Self`, bounds, coherence,
the orphan rule and monomorphised dispatch through traits are in the compiler,
with the fixtures of §6.9 pinning `E0300`–`E0306` and running fixtures under
`tests/e2e/`. The library now speaks the traits too: `Show`, `Eq`, `Ord` and
`Key` are declared in `std/prelude.dux` and answered there for every built-in
scalar and for `string` (the `impl Ord for string` lives with `strings.less`,
which it delegates to); the ordering half of `std/sort` and `std/search` asks
for `Ord` rather than reading `<`; and `HashMap` probes by `Key.hash` and
compares by `Eq.same`, so a key can be a type of the program's own.
What is *not* in: `impl`s for pointers,
`#[derive]` (the four traits above are answered by hand), and `dyn`, which
stays reserved. Iterators (§6.8) are half in: the `for item in walk` loop form
and `List.iter()` are in the compiler (D43); the `trait Iterator<Item>` that
would let generic code ask for a walk is not. A parameter written `impl Trait` is in: it is spread into a bounded
parameter of the function before any name is read, and the parameter it names
borrows the name of the value, so a message about it reads as the line the
program wrote.
The §2 gap table and the §10 questions therefore still stand for
equality and the operators, which are untouched: `==` is still the identity the
checker's lattice hands out, and `std/sort` still carries two merge bodies
because the address of an instantiated generic cannot be taken.

The document reopens §1.1 ("No traits / typeclasses / interfaces") and D22
("Generics are monomorphisation-only, no constraints"). Every "today" claim
below was probed against `duxc` at HEAD on 2026-12-09, before T1; the exact
transcripts are Appendix A.

References: DESIGN §1.1 (the non-goal), §4.6 (generics), §11 risk 4
("Generics without traits ⇒ opaque errors at instantiation sites"), D10 (the
hidden context), D22, D30 (operators are compiler-owned), D35 (the library's
rules are stated once), `docs/stdlib.md` R4 and §16 (iterator machinery
"needs something the language does not have").

---

## 1. What is being proposed

Rust-shaped **traits**: a named set of methods a type can implement, plus
bounds on generic parameters — spelled

```
trait Show {
    fn show(self) -> string
}

impl Show for Point {
    fn show(self) -> string { return $"Point({self.x}, {self.y})" }
}

fn report<T: Show>(x: T) { println(x.show()) }
```

but carried by the dispatch model the language already has — monomorphisation,
with the implementation for each `(trait, type)` pair resolved *at
instantiation* and emitted as a direct call — rather than Rust's vtables. No
lifetimes, no associated types, no `dyn` at first, no operator overloading.
Dynamic dispatch, iterator machinery and deriving are separate, later
milestones inside this same document (§6, §9).

This is a *proposal to consider*, not an argument to do it: §8 states the
recommendation plainly, and §7 states the honest cost.

## 2. The gap today (measured)

Every row is a program one can type today; the message is what `duxc` says.

| what you try | what happens today |
|---|---|
| `p == q` on structs, `[1,2,3] == [1,2,3]` on fixed arrays | `duxc check` is silent; `duxc build` refuses with `E0007` "this operator on `Point` values is not supported yet — the language allows this; this version of the compiler does not compile it yet" |
| `(1,2) == (1,2)`, `Some(1) == Some(1)`, `Shape::Circle(1.0) == …` | `E0201` "there is no `==` on `(i32, i32)` values" — a *verdict*, not a milestone: the checker's operator lattice simply has no entry there |
| `hash(key)` on a struct — which is what `HashMap<Point, i32>.new()` reaches | the errors are reported **inside `std/prelude.dux`**: `Option::Some` cannot match a value of type `prelude.Option<<opaque>>`, plus an `E0133` exhaustiveness refusal, none of them pointing at the user's line |
| `$"{(1,2)}"`, `$"{Some(3)}"` | `E0007` "formatting a value in a `$\"..\"` hole is not supported yet" — while `$"{p}"` on a struct *works* and prints `{ x: 1, y: 2 }`: interpolation is partial, structs only |
| `smallest<Point>(p, q)` where the body says `a < b` | `duxc check` says "no errors"; `duxc build` refuses *inside the generic body* with `E0007`. The definition is never checked; the call site inherits someone else's error |
| `sort(rows.slice(), &by_x)` | the comparator must be `#[no_context]` (R3), may capture nothing, and must reach the call as `&f`; and `std/sort.dux` carries **two full merge implementations** because, in its own header's words, "the address of an instantiated generic cannot be taken, so `sort_ascending` carries its own merge loops reading `<` directly instead of delegating with a generic `less`" |
| `for v in xs` | ranges, arrays, slices and strings only — hard-wired in codegen. `List`/`HashMap` iterate through `.slice()`/`.keys()`; a user type cannot be iterable at all |
| `impl i32 { fn twice(self) -> i32 { return self * 2 } }` | parses, then `E0201` "there is no `*` between `i32` and `i32`": the receiver of an `impl` on a built-in is modelled as a phantom record, so `self` has no usable type. Methods on primitives are unreachable |

The last row aside, none of these are surprises the language decided to keep:
DESIGN §11 risk 4 *names* the instantiation-error problem, and
`docs/stdlib.md` §16 defers iterators precisely because the language lacks
"something it does not have". Traits are the standard answer to both.

## 3. The compiler already has five ad-hoc type classes

Read the refusals above not as "no traits" but as *five closed type classes
implemented inside the compiler*:

1. **`==`** — the operator lattice in `dux_hir/src/ty.rs` admits scalars,
   `bool`, pointers, strings; composites are either `E0201` (never) or `E0007`
   (not yet).
2. **Ordering** — `<` on the same lattice; `strings.less`/`greater` live
   *outside* it because the lattice cannot be extended, which is why `R4`
   splits every std algorithm into "operator-driven or callback-driven".
3. **`hash`** — a builtin keyed on kind codes, and the reason
   `HashMap<K, V>` is closed to user keys.
4. **Interpolation** — codegen walks layouts for structs and refuses
   everything else; the walk is exactly where a `Show` implementation would
   live.
5. **`From`** — the one trait-*shaped* feature in the language: `impl
   From<A, B>` is special-cased in the AST (`ImplDecl::owner_of`,
   `is_conversion`, `dux_ast/src/lib.rs:895`), in the checker's coercion
   table, and in codegen's conversion lowering, and it is what makes `?`
   work.

On top of these, the built-in types carry hardcoded pseudo-methods — `.len()`,
`.data()`, `.offset()`, `.bytes()`, `.runes()` are `if name.name == …` chains
in the checker (`ty.rs:3491`–`3524`) — and the per-type layout descriptors
codegen already emits for `hash` and interpolation are, in everything but
name, compiler-generated dictionaries.

A trait system is the generalisation of what is already there: five special
cases replaced by one mechanism, `impl From` losing its special-casing, and
the closed sets becoming `std/` code that users can implement for their own
types.

## 4. What "Rust-style traits" would mean, feature by feature

| Rust machinery | in this proposal? | why |
|---|---|---|
| `trait` declarations, required + default method bodies | **in** | the core |
| `impl Trait for Type`, multiple impls per type | **in** | the core |
| Bounds `T: Show`, `T: Show + Eq`; bounds on impls `impl<T: Show> Show for Pair<T>` | **in** | the point of the exercise |
| `impl Show` in argument position (sugar for an anonymous type param) | **in** | cheap; `-> impl Show` (existential) is **out** |
| Qualified call `Show::show(p)` as the disambiguator | **in** | needed the moment two traits share a method name |
| `Self` as the implementing type inside trait/impl bodies | **in** | free-form impl headers need it |
| Coherence (one impl per pair) + a light orphan rule | **in** | §6.4; the whole program is visible, so the check is easy |
| `#[derive(Show, Eq, Hash, Ord)]` reusing codegen's layout walks | in, late (T5) | closes the ergonomics gap for keys |
| `dyn Trait`, vtables, fat pointers, object safety | **out** (phase 4) | collides with value semantics and "no unsized types"; §6.6 |
| Associated types, GATs | **out** | `Iterator` takes a trait type parameter instead (`trait Iterator<Item>`) — precedent: `impl From<A, B>` already has multi-parameter impls |
| Operator traits (`Add`, `PartialEq` overloading) | **out** | D30 decided the operator lattice; operators stay compiler-owned (§6.7) |
| Blanket impls over unconstrained params, specialization | **out** | coherence and selection cost; bounded impls (§6.4) are enough for `std` v1 |
| Auto traits, marker traits, lifetimes in bounds | **out** | no Drop, no borrow checker, nothing to auto |

## 5. Options

**Option 0 — status quo.** D22 and R4 stand. The E0007 list stays, `std`
keeps two shapes of polymorphism, `From` stays special-cased, user types
never sort, print, or hash through `std`. A real position, not a default.

**Option 1 — finish the built-ins, no traits.** Make `==`, `hash` and
interpolation total over aggregates (the layout walks are already 80% of the
way), and add fixed-shape attributes — `#[derive_show]`, `#[derive_eq]`,
`#[derive_hash]` — that emit the corresponding builtin operations for a
record. Small, honest, keeps §1.1 literally true. Does not give bounds, does
not check generic bodies at the definition, does not open `HashMap` to user
key types with custom hashing, does not answer iterators.

**Option 2 — type classes, monomorphised (the option the rest of this
document specifies).** `trait` + `impl … for …` + `T: Show` bounds; the
implementation for a bounded call is resolved at instantiation and emitted
as a direct call — no dictionary at runtime, no vtable, no fat pointer, no
object-safety rules. `Show`, `Eq`, `Ord`, `Hash` live in `std/`. This is the
largest single change to the checker since monomorphisation and the only
option that closes the measured gaps with one mechanism.

**Option 3 — Option 2 plus `dyn`.** Fat-pointer trait objects, vtables
emitted per `(trait, type)` pair, object safety. +3–4 sessions on top of
Option 2, with the ABI question of §6.5 answered *now* rather than when the
corpus is committed. Explicitly deferred inside this proposal.

**Option 4 — Rust-complete traits** (associated types, GATs, blanket impls,
specialization, lifetimes in bounds). Rejected as written: it re-imports
exactly the machinery §1.1 exists to keep out.

## 6. Option 2 in detail

### 6.1 Surface

```
pub trait Show {
    fn show(self) -> string                     // required
    fn show_line(self) { println(self.show()) } // default body, checked once
}

pub trait Key {
    fn hash(self) -> u64
    fn same(self, other: Self) -> bool
}

pub trait Ord {
    fn less(self, other: Self) -> bool
}

impl Key for Point {
    fn hash(self) -> u64 { … }
    fn same(self, other: Point) -> bool { self.x == other.x && self.y == other.y }
}

fn sort_ascending<T: Ord>(xs: []T) { … xs[i].less(x) … }
fn report<T: Show>(x: T) { x.show_line() }
fn count_matching(xs: []Point, want: impl Key) -> usize { … }
```

Keywords: `trait`, `Self`, and `dyn` reserved now (all three are free
identifiers today — reserving them is a breaking rename and should happen in
one commit, whether or not `dyn` is implemented). `for` is reused from
`impl X for Y`, which already parses. `where`-clauses stay out: `T: A + B` on
the parameter is the whole bound syntax of v1, and adding trailing `where`
later is additive.

A parameter written `impl Key` is a type the caller picks, told only by what it
must stand behind; two of them in one signature are two types. It is the same
promise `T: Key` makes, so the spelling becomes that before a name is read, and
the parameter it introduces borrows the name of the value it holds — which is
how a message can say `` `want` was written to require `Key` `` about the line
the program wrote. Where else a type may be written (a result, a field, a
variable) it is refused, because no caller is being asked to pick anything.

### 6.2 Receivers and `Self`

Receivers are the forms the language already has: `self` (a copy) and
`self: *T` (through a pointer). There is no `&self`/`&mut self` — D26 decided
the surface. Methods without a receiver (`fn zero() -> Self`) are allowed and
reached only through the qualified form. Inside a trait or impl, `Self` names
the implementing type; outside, it is not a type.

This is also where the `impl i32` bug dies: with a trait, `impl Ord for i32`
gives `self` the type named after `for`, whatever it is — built-in included.
The phantom-record receiver in today's checker gets replaced, and the
hardcoded `.len()`/`.bytes()`/`.runes()` chains become `impl` blocks the
prelude happens to ship.

### 6.3 Checking and dispatch — the actual design

Two facts do most of the work:

- **The checker learns `Ty::Param { id, bounds }`, replacing `Ty::Opaque`
  for type parameters.** This is the single big change: a generic body is
  checked *properly* against the bounds, so `sort_ascending<Point>` with a
  body calling `xs[i].less(x)` reports "the bound `Ord` is not in scope for
  `T`" at the *definition*, and `smallest<Point>` using `<` on a type with no
  `Ord`… well, `<` on a parameter is refused at the definition too (operators
  do not fall through to traits, §6.7). The `Ty::Opaque` silence is
  load-bearing for the whole "M-x silent" strategy — replacing it surfaces a
  wave of new errors in existing fixtures, and that wave is the *feature*.
- **Dispatch is instantiation-time name resolution, not dictionaries.**
  Inside a bounded generic, a trait-method call resolves per substitution to
  the concrete impl and emits a direct call (`dux.Point.Ord.less` beside
  today's instance symbols). The instantiation queue already exists; the
  checker's `in the instantiation of \`X\`, in the body of \`f\`` note
  machinery (`ty.rs:1262`) already exists. Dictionaries in the runtime sense
  are only needed for `dyn`, which is why `dyn` is a separate option.

Method priority: inherent `impl` beats any trait impl; two trait impls that
both apply and neither wins is refused with both names printed; a trait
method is reachable by dot-call only when the trait is in scope — prelude
traits always are, others must be imported. `Show::show(p)` is the
disambiguator whenever `p.show()` is ambiguous.

### 6.4 Coherence

One `impl Tr for Ty` per program — with no separate compilation, the whole
program is visible and the duplicate check is a table lookup. Overlap
(against a bounded impl on the same shape) is refused at declaration. The
orphan rule, stated before any code is written: *an impl must live in a
module that either declares the trait or declares the type* — which lets a
program implement `std`'s `Key` for its own `Point`, and forbids the module
that owns neither. C-imported records count as types declared by the module
that imports them, so `impl Show for ctm` is legal where it is imported.

### 6.5 The hidden context (D10)

Under Option 2 this is free: a monomorphised trait call *is* a direct call to
`Point.show`, and context analysis already runs per instantiation. Trait
methods may allocate like any `fn`; `#[no_context]` on a trait method is
allowed, and a `#[no_context]` impl stays usable as a C callback.

This is also the concrete reason `dyn` is deferred: a vtable's slots must
agree on an ABI, and today's functions disagree — some carry the hidden
context, some opt out. A `dyn` dictionary must therefore pass the context in
every slot (with compiler-emitted thunks for `#[no_context]` impls), which is
a real ABI decision to make *before* the corpus commits to a vtable layout,
not after.

### 6.6 `dyn`, if it ever comes

Value semantics make `dyn` awkward: there is no `Box<T>`, so a `dyn Widget`
value would be a two-word view — `{ data: *Widget-ish, vtable: *VTable }` —
pointing into caller-owned storage exactly like a slice points into an array,
with no destructor (consistent with no-Drop). `[]dyn Widget` is then a
three-word fat slice, which collides with `[]T` being a view of a *sized*
element. Object safety, vtable emission, and the §"no unsized types" wording
all have to be re-decided. Phase 4, open questions, not in this proposal.

### 6.7 Operators, equality, interpolation: what falls through

**Nothing falls through in v1.** `==`, `<`, `+` keep their lattice (D30);
traits provide *named* methods — `less`, `same`, `hash`, `show` — and std
algorithms call those. `sort_ascending<T: Ord>` replaces the two merge bodies
with one; `HashMap<K: Key, V>` demands the bound and every measured `HashMap`
gap closes with a user-written (later derived) `impl Key`. A later, separate
decision can make the built-in `==`/`hash`/`$"{…}"` *consult* `Eq`/`Hash`
when the lattice runs out — the layout walks make that a consumer of the
same tables, not a re-plumbing — but coupling operator semantics to trait
resolution in the same milestone as traits themselves is how designs sink.

### 6.8 Iterators

The loop form landed; the trait did not, and the difference matters.

`for item in walk` now walks any value that hands out one item at a time (D43):
the loop holds the value in a place of its own and calls `next` until the answer
is `None`, binding the loop variable to whatever each `Some` carried. The shape
is the one proposed here — `fn next(self: *Self) -> Option<Item>`, mutating
through a pointer receiver, with the documented caveat that a payload borrowed
from the container dangles if the container dies first, which is the language's
standing policy on views and not a new hole. `List.iter()` is the first walk in
the standard library.

What is missing is the *trait*: `trait Iterator<Item>` with `for v in xs`
looking up `Iterable`. The loop does not need it, because the item type is
readable from the `next` the value itself answers with. Generic code does: a
parameter that asks for "any walk over `i32`" needs a bound that carries a
type, and bounds name traits plain, so `Iterator<i32>` cannot be written yet.
That, not the loop and not the borrow, is what §16 of `docs/stdlib.md` was
waiting for. A lazy adapter (`map`, `filter`, `take`) is the next step on the
same road: each is a record holding the walk it wraps, which needs the bound
above to be generic.

### 6.9 Diagnostics

A new `E03xx` family (the table in DESIGN §"diagnostics" has room):

| code | refusal |
|---|---|
| `E0300` | no `impl` of `Ord` for `Point` (at a bound site) |
| `E0301` | `impl` is missing the method `hash` the trait asks for |
| `E0302` | duplicate `impl` of `Show` for `Point` |
| `E0303` | `p.show()` is ambiguous between `Show` and `Debug`; write `Show::show(p)` |
| `E0304` | the bound `T: Show` is not satisfied at this instantiation |
| `E0305` | `fn wiggle` is not a method of `Show` |
| `E0306` | this module may not write `impl` of `X` for `Y` (orphan rule) |
| `E0307` | an `impl` gives its trait the wrong number of arguments, or a generic `impl` answers a trait that carries parameters |

Every negative rule ships with a fixture that pins its code — the house rule
already holds for `E02xx`.

## Where the work stands (2026-12-09)

**T1, T2, T3 and T4 are in**, each in its own commit with its own tests. T5 is
in except for pointer `impl`s and `#[derive]`. T6 is in except for `DESIGN.md`,
which is the owner's to write.

**The surface.** `trait` with required and default methods; `impl Trait for
Type`, bare and generic with bounds; `Self` as a type; bounds `T: Ord + Show`;
a call that spells its trait out (`Ord.less(a, b)`); `dyn T` refused with a
message naming what is missing; and `impl Trait` in argument position, which
one AST pass turns into a bounded parameter named for the value it holds — the
checker, the back end and the editor never see a second shape.

**The checks.** Coherence, the orphan rule, method-signature agreement, bounds
asked at the call and answered by the type, private methods reached only from
where the trait is visible, ambiguity resolved by spelling the trait out —
`E0300`–`E0306`, each with a negative fixture behind it.

**The checker learned one shape, not three.** A parameter that is bounded reads
as the type parameter, and so do its bounds, which is the circular answer §6.3
warned about: `T: Show` is answered by the `impl Show for T` the caller's type
brings with it. A method call therefore leaves the type alone when the receiver
is a parameter, and reports only what is true — no method the type declares, no
trait in scope answers it, the argument types do not match. That is why the
unbounded generic did not move, and why an `Ord::less(x, y)` between two
unbounded parameters is *still* accepted: nothing yet proves it wrong. A
default body is checked once, against `Self` standing for itself, and every
call site that reaches it through an `impl` re-checks that body with `Self`
settled to the concrete type — which is what turns a bug in the prelude's
`Ord.not_less` into an error at the place that used it.

**Codegen lowers a trait call to a direct call.** A trait's methods get their
own symbols (`Point.Show.show`) and, where nothing inherent claims the plain
name, an alias to it (`Point.show`) — which is how a prelude `impl` answers for
`Option` and `Result`, whose methods the checker knows by the plain name. A
program that declares an inherent method and a trait method of the same name on
the same type keeps the inherent one, at every instantiation, instead of failing
to write an LLVM function twice.

**What the standard library now does, and what it deliberately does not.**
`Show`, `Eq`, `Ord` and `Key` are declared in `std/prelude.dux` — not in a
`std/kinds.dux` of §8's T5 — so every program sees them without an import, and
they are answered there for `bool`, `string` and the ten number types;
`string`'s `Ord` lives in `std/strings` beside the `strings.less` it delegates
to, because a built-in belongs to no module and either side may be written from
anywhere. `Option` answers `Eq`, `Ord` and `Key` over whatever it holds (`None`
sorts first); `Result` answers `Eq` and `Key` over both its arms. The bound is
now load-bearing in the library: `sort.sort_ascending<T: Ord>`,
`search.min<T: Ord>`, `binary_search<T: Ord + Eq>`, and `HashMap<K: Key + Eq, V>`
splits the shape of a table, which asks nothing of a key, from the lookups,
which probe with `Key.hash` and compare with `Eq.same` — so a table keyed by a
type with no `impl` is refused at the call, and `tests/e2e/sort_without_ord/sort_without_ord.dux`
and `tests/e2e/hashmap_without_key/hashmap_without_key.dux` pin that refusal. `std/sort` keeps two
merge bodies, because handing the comparison from `Ord` to the shared merge
still means taking the address of an instantiated generic, which does not parse.
No container answers `Show`, deliberately: a body that showed what a `Some`
holds allocates a string the caller can neither name nor free, and `del` of text
that never came from the allocator stops the program today. So a trait whose
methods hand back text must allocate on every path or on none. `List` is left
alone for that reason and because what two filled lists mean as the same list is
the library's to say, not a mechanical walk's.

**The editor knows the traits.** Hover on a trait reads back what it asks for;
an `impl` naming a trait leads to where the trait is written; a method signature
prints its receiver as the source wrote it rather than the `Self` the parser
kept. What the editor does not do is resolve a call through a receiver: `a.loud()`
is a name after a dot, and it has only ever resolved a name after a *module* —
a gap of the editor's, older than traits, whose fix is the checker's types
reaching the editor rather than the editor walking more syntax.

A bug worth recording, because it was invisible everywhere else: a parameter
that is bounded reads as the type parameter, and so do its bounds, which is
exactly the circular answer the note in §6.3 warned about. It surfaced only
when `sort` started asking for `Ord`: the body's `xs[at].less(x)` resolved as
`Ord::less`, whose arguments are `Self`, and an `i32` argument against a `Self`
parameter is a type mismatch — every bounded ordering would have been refused.
Two smaller ones came with it, both of them a name resolved at the wrong
moment: a literal `1` is a number *whose value is known*, whose shape is an
`i32` for dispatch purposes, and an `impl` for a type that lives in another
module was not found by the orphan rule, which asked whether the type was
declared in this module by name rather than by what the name resolves to.

**Still to do.** Pointer `impl`s (`impl Show for *T`) wait on the same question
§6.4 asks of `==` on a pointer: is a pointer comparable because of the address it
holds or because of the value behind it. `#[derive]` waits on §10/4, since D15
forbids metaprogramming and derive has to be read as something more precise than
that name before it can go in. `docs/stdlib.md` is rewritten to match all this:
R4 names three shapes of generic algorithm with the bound-driven one first, and
R1 carries the rule that a method handing back text allocates on every path. And
T6's remainder is `DESIGN.md`: the grammar of §3.3 and the surface table, and D39
written over §1.1 ("no traits") and D22 ("no constraints") — a decision, not
compiler work.

## 7. Pros and cons

### For

1. **Definition-time checking.** Bounds turn "check is silent, build
   refuses inside someone's generic body" into an error at the definition
   and a named bound at the call site. The instantiation note stops being
   the primary error channel, retiring §11 risk 4.
2. **One mechanism replaces five special cases** — `==`'s lattice,
   ordering, `hash`, interpolation's walk, `impl From`'s machinery — and
   hands `Show`/`Eq`/`Ord`/`Hash` to `std/` where users can implement them.
   Retiring `owner_of`/`is_conversion` is a *simplification* of the
   existing compiler, not an addition to it.
3. **User types become first-class `std` citizens**: sortable by a bound,
   usable as `HashMap` keys, printable, (phase 3) iterable.
4. **`std` shrinks**: one merge body instead of two, comparator callbacks
   and their `#[no_context]` + `&f` + no-capture ceremony disappear from
   algorithm signatures, and R4's two-shape rule collapses to one.
5. **Iterators get an answer** — the one deferred item §16 says needs "something
   the language does not have".
6. **LSP gets real types under the opaque**: hover on `x.show()` resolves,
   completion lists trait methods, hover on a failing bound says which one.
7. **It fits the existing mental model**: `impl` exists, monomorphisation
   exists, `impl From<A, B>` is already an instance with multiple
   parameters; bounds are the missing third of a shape users already meet.

### Against

1. **It reverses a written non-goal.** §1.1, D22, and the "never" list all
   say no; §11 risk 4's opaque-instantiation-errors tradeoff was *accepted*,
   not overlooked. Reversing it is fine once, and only once, on purpose —
   which is what this document is for.
2. **Checker cost.** Trait environments are where Rust's compiler complexity
   lives. The checker is deliberately simple, and every new rule is a
   diagnostic plus a fixture, forever.
3. **Coherence is a new class of refusal** — "your program is rejected for
   *where* the impl is written" — with rules that nobody reads until they
   bite. Stated first (§6.4) or not at all.
4. **Error-quality risk.** "no impl of `Ord` for `Pair<Point>`" chains are
   famous for a reason; the corpus has to pin them.
5. **`Ty::Opaque` is load-bearing.** Today's silent strategy for generic
   bodies means existing fixtures can — and should be expected to — fail
   newly once bodies are really checked. That cleanup is part of the cost.
6. **Transition duality.** Comparators and bounds both work during the
   migration; D35's "stated once" is violated until `std` finishes moving,
   so the migration must be *bundled* with the feature or not started.
7. **It is not Rust's traits.** No closures, no `dyn`, no `Box<dyn>`, no
   operator overloading, no associated types — a Rust user will expect each
   and meet a refusal. The documentation must be louder about this than
   usual.
8. **`dyn` temptation.** A half-feature people will call half; and its ABI
   (§6.5) gets *harder* to decide later, with the corpus committed.
9. **Effort lands before other stated goals** (JIT milestone, cinterop
   hardening, LSP depth, xudlib). Roughly: Option 2 is about 60% of the
   size of the generics milestone (M5); Option 3 adds ~40% more; the `std`
   migration rides along at ~1–2 more. Sessions, not hours: **T1–T6 ≈ 7–10
   compiler sessions**, and that is the honest number.
10. **Syntax and surface churn**: three reserved words, two declaration
    forms, formatter/dump round-trips, grammar, the surface table — small
    per item, real in aggregate.

## 8. Work required

One commit per step, tests per step, each independently shippable except T3,
which is the hinge. Sizes: S ≤ ~300 lines of compiler+tests, M ≈ 300–800,
L > 800.

| # | step | crates, files | size |
|---|---|---|---|
| T1 | Reserve `trait`/`Self`/`dyn`; AST (`Decl::Trait`, `ImplDecl` gains the trait name and `for`-type, `TypeParam.bounds`, `Path::Qualified`); parse trait blocks, `impl … for …`, bounds, `impl Tr` in argument position; dump + fmt round-trip | `dux_lexer` keyword enum; `dux_ast` (decls, `dump.rs`, `fmt.rs`); `dux_parser` | M |
| T2 | Trait declarations in resolve: names, visibility, method-signature agreement (`E0301`, `E0305`), coherence and orphan pass (`E0302`, `E0306`), trait-in-scope tracking | `dux_hir/src/resolve.rs` | M |
| T3 | **The checker.** `Ty::Param { id, bounds }` replaces `Ty::Opaque` for parameters; bound environment through body checking; bound satisfaction at call sites (`E0300`, `E0304`); method resolution inherent → trait-in-scope → qualified (`E0303`); default bodies checked once; the fixture wave §7/against-5 predicts | `dux_hir/src/ty.rs` | L |
| T4 | Codegen: trait-method calls inside instantiations become direct calls to the concrete impl (symbol scheme `Type.Trait.method` beside today's instance keys); the instantiation queue already exists | `dux_codegen/src/lower.rs` | M |
| T5 | `std`: `std/kinds.dux` with `Show`/`Eq`/`Ord`/`Key`; impls for scalars, `string`, `rune`, pointers; `sort` loses a body; `search.min/max` gain the `Ord` bound; `HashMap<K: Key, V>`; `Option`/`Result`/`List` impls in the prelude; R4 and the `stdlib.md` rules rewritten to match; `#[derive(Show, Eq, Hash, Ord)]` reusing the layout walks | `std/`, `dux_codegen` (derive lowering), `docs/stdlib.md` | L |
| T6 | Surface and docs: DESIGN grammar §3.3 + surface table + §1.1/§4.6/D22 superseded by D39; `example/traits/traits.dux` + README; e2e fixtures (both builds) and negative fixtures per `E03xx`; LSP hover/complete/goto through the new resolution | `DESIGN.md`, `example/`, `tests/`, `dux_lsp` | M |

`dyn` (Option 3) would be T7–T9 (fat pointers, vtable emission with the
context ABI of §6.5, object safety) at +3–4 sessions; iterators (phase 3)
ride after T5 at their own milestone.

## 9. Recommendation

**Recommend Option 2, staged, with the `std` migration bundled — but only
against owner answers §10/1–3 being yes.** Concretely:

- Adopt bounds + named-method traits (`Show`, `Eq`, `Ord`, `Key` in `std`),
  static dispatch only, no operator overloading, no `dyn`, no associated
  types; `#[derive]` and iterators at the tail; reserve the keywords in T1.
- If the answer to "should `std` own Show/Eq/Hash/Key?" is *no*, do
  **Option 1 instead** — it closes the measured `==`/`hash`/interpolation
  gaps at a fraction of the cost and keeps every decision on the books.
- Do not do Option 2 *without* the std migration: a feature the library
  doesn't use is surface area for nothing.
- Do not schedule Option 3/4 in the same breath; make `dyn` re-proposed
  against a corpus that already uses static traits.

## 10. Questions for the owner

1. Is D22 open, and is §1.1's "No traits" reversed (making this D39)?
2. Do the built-ins (`==`, `<`, `hash`, `$"{}"`) stay compiler-owned (this
   proposal), or is a trait fall-through wanted, and when?
3. Coherence: is "the impl lives where the trait or the type is declared"
   the rule?
4. Is `#[derive(…)]` acceptable under D15's no-metaprogramming rule? (It is
   a fixed set of templates, not a comptime interpreter — but D15 is the
   owner's, and "derive" reads like metaprogramming until you read it.)
5. Iterators: bundled into the trait roadmap (phase 3) or left as their own
   decision later?
6. `dyn`: accept the §6.5 ABI risk of deciding it later, or reserve `dyn`
   now and re-propose before T7?
7. Keyword: `trait` (Rust), or `interface`/`class`/`protocol`/`concept`?
   And does `impl … for …` stay, since `impl` already exists?
8. Is the standard set `Show`/`Eq`/`Ord`/`Key`, smaller (`Show` only), or
   named differently (house spelling prefers words like `same`/`less` over
   `eq`/`lt`)?

---

## Appendix A — measured probes, 2026-12-09, `duxc` at HEAD

```
$ duxc build eqrec.dux          # struct ==, and [i32;3] == alike
eqrec.dux:6:8: error[E0007]: this operator on `Point` values is not supported
  by this compiler build yet
  = this is a milestone limitation, not a language decision
                                # (`duxc check eqrec.dux` says: no errors)

$ duxc check eqtup.dux          # (1,2) == (1,2); Option says the same
eqtup.dux:5:8: error[E0201]: there is no `==` on `(i32, i32)` values

$ duxc build interp.dux         # $"{(1,2)}"
interp.dux:4:5: error[E0007]: formatting a value in a $".." hole is not
  supported by this compiler build yet
$ duxc run interprec.dux        # $"…"{p} on a struct works, structs only:
{ x: 1, y: 2 }

$ duxc check hsh.dux            # HashMap<Point, i32>.new() — reported in the library
std/prelude.dux:337:13: error[E0201]: `Option::Some` cannot match a value of
  type `prelude.Option<<opaque>>`        # … and 25 more, none at the user's line

$ duxc check smallest.dux       # fn smallest<T>(a,b){ a < b } called with Point
no errors: package main, 2 function(s), 0 warning(s)
$ duxc build smallest.dux
smallest.dux:4:15: error[E0007]: this operator on `Point` values is not
  supported by this compiler build yet   # inside the generic body, not the call site

$ duxc check implprim.dux       # impl i32 { fn twice(self) -> i32 { self * 2 } }
implprim.dux:3:36: error[E0201]: there is no `*` between `i32` and `i32`
```
