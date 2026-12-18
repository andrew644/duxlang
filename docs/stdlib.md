# The Dux standard library — design for `strings`, `fs`, `sort`, `search`, `algo`, `math`

Status: **design for implementation.** §1–§4 are the rules, §5–§11 are the interfaces that
get built, §12 is what the compiler must learn first, §13–§16 are the worked example,
the tests, the order of work, and the roadmap.

The driving use case is **Advent of Code**: read a puzzle input, cut it into numbers and
words, put them in a `List`/`HashMap`, sort and search them, print two answers. Every
decision below is taken against that program shape, and every signature in §5–§11 was
probed against the current compiler — nothing here promises a construct `duxc` refuses.

---

## 1. Scope

### 1.1 In this document

| area | module | today | after |
|---|---|---|---|
| text | `std/strings` | 8 functions | ~40 functions + `Buffer` |
| files | `std/fs` | 9 functions | 17 functions + `Lines` |
| ordering | `std/sort` | — | 6 functions |
| finding | `std/search` | — | 18 functions |
| transforming | `std/algo` | — | 13 functions |
| numbers | `std/math` | `sqrt` | 16 functions |
| the prelude | `std/prelude` | `List`, `HashMap`, `Option::unwrap_or` | `+ Option::unwrap`, the `Result` methods, `List` and `HashMap` methods |

### 1.2 Out of this document, on purpose

`HashSet`, `Deque`, `Grid`, `graph` (BFS/Dijkstra), `path`, `rand`, `time` beyond
`std/time`, serialisation, and any general iterator/"lazy adapter" machinery. Each is a
milestone of its own (§16). Walking a collection is no longer one of them: `for item in walk`
walks anything whose `next()` answers `Option<T>` (D43), and `List.iter()` is the standard
library's walk over a `List`. The lazy adapters — `map`, `filter`, `take` — still are, because
each is a generic record holding the walk it wraps and a bound cannot yet carry a type
(`docs/traits.md` §6.8). A `List` you fill and a `for` that walks it is the v1 idiom.

---

## 2. Rules every module follows

These are not style preferences; each one keeps the debug allocator's leak report and the
type checker honest, and keeps two modules from solving the same problem two ways.

**R1 — a result is either a view or an owned value, and the function says which.**
*View*: borrowed from an argument (or from a record you already hold), no allocation, must
not be `del`'d. *Owned*: built from the `context` by this call, and you own it — `del` for a
`string`/`[]T`, `destroy` for a `List`/`HashMap`/`Buffer`. The doc comment of every function
that returns one starts with `View:` or `Owned:`. There is no third kind: no function hands
back something it kept a reference to. A trait method that hands back a `string` is held to
the same rule on *every* path: `del` refuses text that never came from the allocator, so an
`impl` that allocates on one arm and returns a literal on the next leaves the caller nothing
correct to do — which is why nothing in `std` shows a container (§5).

**R2 — the caller owns every collection.** A function returning `List<T>` transfers the
`List` to the caller, who `destroy`s it. The *elements* of a `List<string>` made by cutting
text are views (D32) and need nothing. A function that would only *append* to a collection
takes `into: *List<T>` and returns nothing, so no ownership moves at all — this is the
preferred shape inside a loop.

**R3 — a function that allocates nothing is `#[no_context]`.** Only a `#[no_context]`
function has an address, and only an address can be handed over as a comparator or a
predicate (`sort.sort(xs, &strings.less)`). Predicates and comparators are exactly the
functions that never allocate, so marking them `#[no_context]` costs nothing and buys the
whole callback API. A function that allocates cannot be marked, so it can never be passed
as a callback — which is the right outcome anyway.

**R4 — a generic asks, of the type it walks, exactly what it uses.** A generic body is
checked symbolically: what a *bounded* parameter may do is exactly what its bounds name
(`xs[at].less(x)` needs `Ord`, and `+` on a parameter needs a trait that says so), while an
*unbounded* parameter is checked only where the checker can prove it wrong today. Three
shapes follow, and the first is the one a new algorithm should reach for:
* **bound-driven** — `sort.sort_ascending<T: Ord>`, `search.min<T: Ord>`,
  `HashMap<K: Key + Eq, V>`: the thing being walked answers the question itself, so a
  record the program declared sorts and keys a table with no name of its own written into
  `std`. For the built-ins the prelude answers: `bool`, `string` and the ten number types
  implement `Show`, `Eq`, `Ord` and `Key`.
* **callback-driven** — `sort.sort<T>`, `search.find_if<T>`, `algo.map<A, B>`: the callback
  is a named `#[no_context]` function, passed as `&name` (R3). A trait method has no address
  to hand over (§3.2), so an algorithm whose order is *not* the type's own — sort by another
  field, text by a rule the type does not carry — takes a function. This is also the only
  shape that has worked for text and records until now, so it stays.
* **operator-driven** — `algo.sum<T>`, `algo.dedup<T>`, `search.find<T>`: the operators do
  the work. Numbers and `rune`s substitute; text and records do not, and nothing checks the
  call, because nothing was asked of `T`. It is the loose shape of the three and is kept
  where it already serves, not written anew.

**R5 — a type parameter must appear in a parameter type.** `m.f<T>(x)` does not parse
today (§3.3), so a module's generic function is reachable only through inference. Anything
whose `T` appears only in the result is unreachable across a module boundary and is not
part of this design.

**R6 — failure is a value.** `Option<T>` for "the answer may not be there" (`find`,
`parse_i64`, `read`), `bool` for a question (`exists`, `write`), `panic` only through
`unwrap`/`expect`/`assert`. A library function does not stop the program for a condition the
caller could have checked.

**R7 — ASCII at the byte level, full UTF-8 at the rune level, and never an allocation the
caller cannot see.** `.runes()` returns a `[]rune` the context owns, so `for r in
text.runes()` leaks a block the program cannot name (§3.6). The library's byte predicates
take `u8` and are ASCII-only and total; the library's rune walks decode in place
(`strings.for_each_rune`) so nothing is allocated.

**R8 — sorts are stable, searches are documented against their precondition.** A stable
sort keeps equal elements in input order, which is what makes a second sort by another key
meaningful; ties in AoC answers should never depend on a shuffle. `search.binary_search`
and `search.lower_bound` are undefined-garbage on unsorted input, and say so in one line;
`sort.is_sorted` is the check.

**R9 — the prelude imports nothing.** It is read into every program; a `std/prelude` that
depends on `std/algo` would drag `std/algo` into programs that never name it, and would
make the two impossible to test apart. Where the prelude and a module offer the same
ability (`List::reverse` and `algo.reverse`), the prelude's copy is written out.

**R10 — words, not symbols.** `less` not `<`, `push_all` not `+=`, `keep_if` not `filter`
where a name would collide with a keyword, `first`/`last` not `[0]`/`[^1]`. Operators are
the traits a type answers (D40), not names a module exports — a module that must name a
relation names it in words, and a caller who wants the symbol writes the `impl`. Names
follow the existing library's voice: `starts_with`, `split_lines`, `parse_int`,
`read_bytes`.

---

## 3. What the compiler can and cannot do (probed 2026-12-05, and for traits again)

The library is written in Dux, so the language's exact edges are part of the design. Every
row below was measured with `duxc run` against the current build, not read off the design.

### 3.1 Works today, and the library leans on it

| capability | evidence |
|---|---|
| generic function taking a comparator: `fn pick<T>(xs: []T, before: fn(T, T) -> bool)`, called `pick<i32>(&xs, &below)` | probe: sorts in place, debug and release |
| operators inside a generic body (`sum += xs[at]`, `xs[at] < xs[low]`) | probe: `sum<T>`, `smallest<T>` |
| zero from an untyped literal in a generic body: `total: T = 0` | probe: `sum<i32>` |
| `make(T, n)` / `del` inside a generic, returning `[]T` | probe: `copy_of<T>` |
| two type parameters, callback with both: `fn map_all<A, B>(xs: []A, into: *List<B>, turn: fn(A) -> B)` | probe: cross-module, inferred |
| `if Some(v) := callback(v)` pattern condition inside a generic | probe: `keep_map<A, B>` |
| module-qualified generic call with **inferred** arguments: `trans.map_all(xs, &out, &label)` | probe |
| record containing a `List`, with methods, used across modules; `Option<Record>` matched with a pattern condition | probe |
| tuple returns: `fn triple() -> (i64, i64, i64)`, `t.0` | probe |
| field access through a **value** receiver of a generic record, and `make(T, n)` under it | fixed while writing `HashMap::keys` (§12.4): the checker typed a bare `self` as nothing, so `make(B, self.count)` reported "`make` counts elements, and `<opaque>` is not a number" |
| `impl Result<T, E>` in the prelude, `panic(reason)` as the last arm of a `match` | probe: `is_ok`/`unwrap`/`unwrap_or`/`ok` |
| `impl HashMap<K: Key + Eq, V>`: an `impl` that asks its key questions, and a generic `impl` of a trait over the type it holds | probe, and `tests/e2e/hashmap_keys/hashmap_keys.dux` |
| a bounded parameter's methods are exactly its bounds', and the call decides which body runs: `sort.sort_ascending<T: Ord>` reading `xs[at].less(x)` | probe, and `tests/e2e/std_traits/std_traits.dux` |
| a record the program declared answering `Ord`/`Key` reaching `std`'s algorithms, with no name of its own written into `std` | `tests/e2e/std_traits/std_traits.dux`, `tests/e2e/hashmap_keys/hashmap_keys.dux` |
| wrapping integer arithmetic — no overflow trap in either build | probe: `0 - (i64::MIN as u64)` answers 9223372036854775808 |
| `for i, v in xs` over arrays and slices, `&arr` → `[]T`, `xs[a..b]` views | corpus |

### 3.2 Refused, and worked around by the design

| limitation | consequence for the API |
|---|---|
| **`&generic_fn<T>` does not parse** — the address of an instantiated generic cannot be taken | `sort_ascending<T: Ord>` cannot delegate to `sort<T>` with a comparison borrowed from `Ord`: a trait method has no address either. The bound-driven and callback-driven algorithms are separate bodies (R4), not one wrapped in the other. |
| **`m.f<T>(x)` does not parse** — a qualified call cannot carry type arguments | R5: type parameters appear in parameter types, so inference always has something to read. |
| **an `impl` of another module's type is the orphan rule's business (E0306)** | A *trait* `impl` may be written where either the trait or the type was declared, and a built-in belongs to no module, so `impl Ord for string` is at home in `std/strings`. An *inherent* `impl` of a foreign type is still refused, so every new method on `Option`/`Result`/`List`/`HashMap` goes in `std/prelude`, and every other algorithm is a free function over a slice or a `*List<T>` |
| **`pub` inside `impl` is refused** | methods are written bare; visibility of a method is the module's business, as it is for `List::push` today |
| a `$".."` hole may not contain a quote | tests and examples bind the text to a local first; not a library problem |
| `#[no_context]` may not allocate (`$"{n}"` in one is E0007) | R3's split is real: predicates are `#[no_context]`, builders are not |
| `.runes()` allocates a `[]rune` the loop cannot name | R7: `strings.for_each_rune`, `strings.rune_count` decode without allocating |
| a `panic` reports the line of the `panic` call, not the caller's | a library function that stops the program cannot name the line the caller wrote, so its message names *what* stopped it (`unwrap of a None`) and `expect` exists to let the caller add the reason it cares about |
| `main` takes no parameters, so a program cannot see `argv` | input arrives by file path or stdin (§12.2); argv is a language item for later (§16) |

### 3.3 The two compiler changes this library needs (§12)

1. `[]u8 as string` and `string as []u8` are refused by code generation even though a
   `string` *is* a `{ data, len }` view over bytes (M3). `strings.Buffer::text()` needs it,
   `fs.read` is worse without it (it measures with `strlen`, so bytes past a NUL vanish),
   and every byte-vs-text boundary in an AoC program needs it.
2. `duxc run` hands the program a null stdin, so a program that reads its input cannot be
   run by the compiler driver at all.

---

## 4. Module map

```
std/prelude    Option, Result, List, HashMap + their methods      (implicit in every file)
std/strings    text: predicates, trim, cutting, Buffer, numbers   import "std/strings"
std/fs         files, lines of a file, stdin                      import "std/fs"
std/sort       ordering a slice                                   import "std/sort"
std/search     finding in a slice                                 import "std/search"
std/algo       walking, filling, reshaping a slice                import "std/algo"
std/math       numeric helpers AoC reaches for                    import "std/math"
std/vec        Vec2/Vec3: positions, velocities, directions       import "std/vec"
std/mem        Arena                                              (unchanged)
std/c          C text across the boundary                         (unchanged)
std/fmt        println/print by name                              (unchanged)
std/time       clock                                              (unchanged)
std/threads    worker threads                                     (unchanged)
```

The split between `search`, `algo` and `sort` is by question asked: *is it there / where*
(`search`), *put them in order* (`sort`), *make something else out of them* (`algo`).
`min`, `max`, `count`, `any` are `search`; `sum`, `map`, `reverse` are `algo`.

---

## 5. `std/prelude`

`Option` and `Result` are predeclared enums; `List` and `HashMap` are prelude Dux. The
additions are the methods a program reaches for in the first five minutes of an AoC day.

The prelude is also where the four traits the language brings are declared, so that every
program sees them without an import and no module has to be named to compare two things:

```dux
trait Show { fn show(self) -> string }
trait Eq   { fn same(self, other: Self) -> bool }
trait Ord  { fn less(self, other: Self) -> bool }   // `not_less`, `greater`, `at_least` come free
trait Key  { fn hash(self) -> u64 }

impl HashMap<K: Key + Eq, V>      // the lookups probe by `hash`, compare by `same`
```

They are answered here for `bool`, for the ten number types, for `string` (whose `Ord` sits
in `std/strings` beside the `strings.less` it delegates to, because a built-in belongs to no
module and either half may be written from anywhere), for `Option<T>` over whatever it holds
(`None` sorts first) and for `Result<T, E>` over both arms. Not for `List`, and no container
answers `Show`: see R1. A method of a *pointer* is reached through what the pointer points
at, which is a decision about ownership this library has not made yet.

```dux
impl Option<T>
    fn unwrap(self) -> T                    // the value, or panic("unwrap of a None")
    fn expect(self, reason: string) -> T    // the value, or panic(reason)
    // already there: unwrap_or, is_some, is_none

impl Result<T, E>
    fn is_ok(self) -> bool
    fn is_err(self) -> bool
    fn unwrap(self) -> T                    // the value, or panic carrying the error text
    fn unwrap_err(self) -> E                // the error, or panic
    fn unwrap_or(self, fallback: T) -> T
    fn ok(self) -> Option<T>                // drop the error
    fn error(self) -> Option<E>             // drop the value

impl List<T>
    fn first(self) -> Option<T>
    fn last(self) -> Option<T>
    fn push_all(self: *List<T>, more: []T)              // extend by a view
    fn remove(self: *List<T>, at: usize) -> Option<T>   // shift the tail down
    fn reverse(self: *List<T>)

impl HashMap<K, V>                          // the shape, which asks nothing of a key
    fn len(self) -> usize
    fn keys(self) -> []K                    // Owned: a fresh span, caller `del`s
    fn values(self) -> []V                  // Owned: a fresh span, caller `del`s

impl HashMap<K: Key + Eq, V>                // the lookups, which need a key that answers
    fn get_or(self, key: K, fallback: V) -> V
    fn remove(self: *HashMap<K, V>, key: K) -> Option<V>
```

Notes.

* `unwrap`/`expect` exist because `panic(reason)` exists; `docs/status.md` lists them as the
  last thing waiting on the panic runtime, and that runtime is in. The stop is reported at
  the `panic` inside the prelude, which is the furthest the runtime can see (§3.2), so the
  sentence says which door was opened and `expect` lets the caller supply the reason.
  `Result::unwrap` never names the payload it holds: a generic body has no way to turn an
  arbitrary `E` into text, so a wrong `unwrap` on a `Result<T, i32>` would not compile if
  the message tried to print the `i32`.
* No `Option::map`, `and_then`, `Result::map_err`: a method may not carry type parameters of
  its own (E0007), and `Option<T>`'s own `T` is not enough to name the result. `match`,
  `?`, `.?`, `??` and `unwrap_or` are the composition tools. This is a language shape, not a gap here.
* `HashMap::remove` uses backward-shift deletion over the open-addressed span, so `probe`
  still stops at a genuinely empty slot and no tombstone state is needed. `keys`/`values`
  answer in slot order, which is neither sorted nor stable across a rehash — they are for
  walking, not for a pinned order.
* `List::remove` is `O(n)` and says so; a program that removes from the front constantly
  wants an index cursor or two lists, which is §16's `Deque`.

---

## 6. `std/strings`

Text is a view: `{ data, len }` over bytes. Every function here either answers about text,
answers with a view of the text it was handed, or builds from the `context`.

### 6.1 Order and comparison — all `#[no_context]`

```dux
pub fn less(a: string, b: string) -> bool          // existing, gains #[no_context]
pub fn greater(a: string, b: string) -> bool
```

`&strings.less` and `&strings.greater` are the comparators `sort.sort` and
`search.search_by` take. Byte order, which is what "sort the words" means. The same
question is asked two other ways now: `impl Ord for string` is written here — a built-in
belongs to no module, so an `impl` for one may be written where the trait is or where the
function that answers it is — and it delegates to `strings.less`, so `"a".less("b")`,
`search.min` and `sort.sort_ascending` all mean what this says they mean.

### 6.2 Questions and scanning — all `#[no_context]`

```dux
pub fn starts_with(text: string, prefix: string) -> bool     // existing
pub fn ends_with(text: string, suffix: string) -> bool       // existing
pub fn contains(text: string, needle: string) -> bool        // existing
pub fn find(text: string, needle: string) -> Option<usize>   // existing: byte offset
pub fn find_from(text: string, needle: string, low: usize) -> Option<usize>
pub fn find_last(text: string, needle: string) -> Option<usize>
pub fn count_matches(text: string, needle: string) -> usize  // non-overlapping
pub fn rune_count(text: string) -> usize                     // decoded length, no allocation
pub fn for_each_rune(text: string, visit: fn(rune))          // decodes in place
```

`find` on an empty `needle` answers `Some(0)`, as an empty slice does match at the front.
`count_matches` steps by the needle's length, so `count_matches("aa", "aa")` is 1.
`for_each_rune` decodes UTF-8 the way `.runes()` does — a short sequence yields U+FFFD and
steps one byte — and allocates nothing.

### 6.3 Byte classes — ASCII, all `#[no_context]`, all taking `u8`

```dux
pub fn is_space(b: u8) -> bool      // ' ' \t \n \r \v \f: the ones isspace names
pub fn is_digit(b: u8) -> bool
pub fn is_hex_digit(b: u8) -> bool
pub fn is_alpha(b: u8) -> bool
pub fn is_alnum(b: u8) -> bool
pub fn is_upper(b: u8) -> bool
pub fn is_lower(b: u8) -> bool
pub fn upper_byte(b: u8) -> u8      // ASCII case only; other bytes come back unchanged
pub fn lower_byte(b: u8) -> u8
```

Byte classes are the fast path and the one a `fn(u8) -> bool` slot can use. A rune-level
question is `strings.is_alpha(rune as u8)` at best, and outside ASCII the answer is "no";
that is stated rather than papered over.

### 6.4 Trim and cut — every answer is a `View:`

```dux
pub fn trim(text: string) -> string          // both ends, is_space
pub fn trim_left(text: string) -> string
pub fn trim_right(text: string) -> string
pub fn trim_matches(text: string, cutset: string) -> string   // both ends, any byte in cutset

pub fn split(text: string, sep: string) -> List<string>            // existing (D32)
pub fn split_lines(text: string) -> List<string>                   // existing, drops \r
pub fn split_whitespace(text: string) -> List<string>              // runs of blanks, no empty part
pub fn split_matches(text: string, cutset: string) -> List<string> // runs of cutset, no empty part
```

`split` keeps empty parts because `a,,b` cut on `,` is three parts; `split_whitespace` and
`split_matches` drop them because a run of blanks is one separator, which is what "the
words on a line" means. `split_lines` keeps an empty line because a blank line is a line.
All four answer a `List<string>` of views (R2): `destroy` the list, owe nothing for the parts.

### 6.5 Building — every answer is `Owned:`

```dux
pub struct Buffer { items: List<u8> }

impl Buffer
    fn new() -> Buffer
    fn push(self: *Buffer, text: string)
    fn push_byte(self: *Buffer, b: u8)
    fn push_rune(self: *Buffer, r: rune)          // encodes UTF-8
    fn push_int(self: *Buffer, value: i64)
    fn len(self) -> usize
    fn is_empty(self) -> bool
    fn text(self) -> string                       // View: valid until the next push
    fn bytes(self) -> []u8                        // View: the same storage
    fn clear(self: *Buffer)
    fn destroy(self: *Buffer)

pub fn join(parts: []string, sep: string) -> string
pub fn replace(text: string, from: string, to: string) -> string
pub fn repeat(text: string, count: usize) -> string    // existing: now one allocation
pub fn to_upper(text: string) -> string
pub fn to_lower(text: string) -> string
```

`Buffer` is the answer to "`a + b` allocates and the temporary is nobody's to free": one
`List<u8>` that doubles, one `text()` view at the end, one `destroy`. `repeat` is rewritten
on it — today it allocates `count` strings and keeps the last.

`text()` is a view of the buffer's storage, so pushing after taking it can move the storage
and leave the view pointing at the old block. That is the documented cost of not copying;
`push` is the only thing that moves, and a program that wants a lasting copy says
`buf.text() + ""`.

`Buffer.push_int` writes digits straight into the storage (`i64::MIN` included, by counting
the magnitude in `u64`, where the wrap is exact) so a program can build a number's text
without a hole.

### 6.6 Numbers in text

```dux
pub fn parse_int(text: string) -> Option<i32>     // existing
pub fn parse_i64(text: string) -> Option<i64>     // existing
pub fn parse_usize(text: string) -> Option<usize> // existing
pub fn parse_i8(text: string) -> Option<i8>
pub fn parse_i16(text: string) -> Option<i16>
pub fn parse_i32(text: string) -> Option<i32>
pub fn parse_u8(text: string) -> Option<u8>
pub fn parse_u16(text: string) -> Option<u16>
pub fn parse_u32(text: string) -> Option<u32>
pub fn parse_u64(text: string) -> Option<u64>
pub fn parse_f32(text: string) -> Option<f32>
pub fn parse_f64(text: string) -> Option<f64>
pub fn parse_radix(text: string, radix: u32) -> Option<i64>   // 2..=36
pub fn is_number(text: string) -> bool
pub fn numbers(text: string) -> List<i64>         // Owned: every integer in the text
```

The integer reads share one rule, stated once: blanks, an optional sign, at least one digit,
blanks, the end — anything else is `None`, and digits past what the type holds are `None`
rather than a wrapped number (D32). `parse_int` stays as the `i32` everyone already writes,
and `parse_i32` is its exact twin spelled in the family's voice.

`parse_f64` reads sign, digits, a fraction, and an `e`/`E` exponent, accumulating the
digits into an integer and scaling once at the end: accurate to the last bit of the `f64`
for anything an AoC input holds, not `strtod`-correct for a 300-digit decimal. It accepts
no `inf`, no `nan`, no leading `+.` and no hex float — those inputs are `None`.

`numbers("x=2, y=-4")` answers `[2, -4]`: it scans for a sign followed by a digit and reads
the run, which is the parse that survives "the separators are punctuation, and the minus
signs are part of the numbers". The `List` is owned; the `i64`s in it are values.

---

## 7. `std/fs`

The file is the feature; the C library already speaks it, so this stays a thin, honest
layer over `stdio`. Text travels as a `string`, and one allocation backs each read.

### 7.1 Existing, unchanged in signature

```dux
pub fn exists(path: string) -> bool
pub fn read(path: string) -> Option<string>
pub fn read_bytes(path: string) -> Option<[]u8>
pub fn write(path: string, text: string) -> bool
pub fn write_bytes(path: string, bytes: []u8) -> bool
pub fn join(one: string, two: string) -> string
pub fn cwd() -> string
pub fn exe_dir() -> string
```

`read` changes in one way: it stops measuring the buffer with `strlen` and hands back the
byte count `fread` reported (§12.1), so a file with an embedded NUL keeps the bytes after
it. Its comment apologises for that loss today; the apology is withdrawn.

### 7.2 New

```dux
pub struct Lines { whole: string, parts: List<string> }   // owns both

impl Lines
    fn len(self) -> usize
    fn get(self, at: usize) -> Option<string>
    fn slice(self) -> []string            // View: the lines, borrowed from `whole`
    fn text(self) -> string               // View: the whole file, newlines intact
    fn destroy(self: *Lines)              // one call frees the text and the list

pub fn read_lines(path: string) -> Option<Lines>          // Owned: the file, cut into lines
pub fn size(path: string) -> Option<i64>                   // bytes, or None
pub fn append(path: string, text: string) -> bool
pub fn dir(path: string) -> string         // View: up to the last separator
pub fn base(path: string) -> string        // View: after the last separator
pub fn stem(path: string) -> string        // View: base without its last extension
pub fn extension(path: string) -> string   // View: after the last dot of the base, or ""
pub fn read_stdin() -> Option<string>                      // Owned: all of stdin
pub fn read_stdin_lines() -> Option<Lines>                 // Owned: stdin, cut into lines
```

`Lines` exists so that "the file, as lines" is one owned thing with one `destroy`. A
`List<string>` alone cannot own the text the parts point into, and a `read_lines` that
returned only the list would guarantee a leak report on every run. `read_lines(path)` is
exactly `read` then `strings.split_lines` then a record that keeps the text alive; there is
no public constructor that takes a `string` the caller still holds, because the record
cannot tell an owned text from a borrowed one.

`dir`, `base`, `stem` and `extension` are pure text on the path — no syscall, no existence
claim — and follow the one-separator rule `join` already uses (`/`). A path with no
separator answers `dir("") == ""`, `base(path) == path`; a base with no dot answers
`extension("")`.

`read_stdin` grows a byte buffer in 8 KiB steps over the C `read(0, ..)` until it reports
the end, so a pipe of any length works; `read_stdin_lines` is the same bytes in a `Lines`.

---

## 8. `std/search`

Everything here reads a `[]T` and never writes it. The ordering forms ask `Ord` of the
element, and `Eq` as well where they also test for one; the `…_if`/`…_by` forms ask nothing,
because the caller's function answers instead. `find`, `contains` and `count` still compare
by `==`, which is the identity of what was handed over — a view, a number, the address a
pointer holds — and not the value a pointer points at.

```dux
pub fn find<T>(xs: []T, value: T) -> Option<usize>                 // first index where ==
pub fn find_last<T>(xs: []T, value: T) -> Option<usize>
pub fn find_if<T>(xs: []T, test: fn(T) -> bool) -> Option<usize>
pub fn find_last_if<T>(xs: []T, test: fn(T) -> bool) -> Option<usize>
pub fn contains<T>(xs: []T, value: T) -> bool
pub fn contains_if<T>(xs: []T, test: fn(T) -> bool) -> bool
pub fn count<T>(xs: []T, value: T) -> usize
pub fn count_if<T>(xs: []T, test: fn(T) -> bool) -> usize
pub fn any<T>(xs: []T, test: fn(T) -> bool) -> bool
pub fn all<T>(xs: []T, test: fn(T) -> bool) -> bool
pub fn none<T>(xs: []T, test: fn(T) -> bool) -> bool

pub fn min<T: Ord>(xs: []T) -> Option<T>               // first least, `Ord.less`
pub fn max<T: Ord>(xs: []T) -> Option<T>               // first greatest
pub fn min_at<T: Ord>(xs: []T) -> Option<usize>
pub fn max_at<T: Ord>(xs: []T) -> Option<usize>
pub fn min_by<T>(xs: []T, before: fn(T, T) -> bool) -> Option<T>
pub fn max_by<T>(xs: []T, before: fn(T, T) -> bool) -> Option<T>

pub fn binary_search<T: Ord + Eq>(xs: []T, value: T) -> Option<usize>   // sorted by `less`
pub fn lower_bound<T: Ord>(xs: []T, value: T) -> usize              // first index not less
pub fn upper_bound<T: Ord + Eq>(xs: []T, value: T) -> usize              // first index greater
pub fn search_by<T>(xs: []T, value: T, before: fn(T, T) -> bool) -> Option<usize>
```

An empty slice answers `None` / 0 / `false` for `any` and `true` for `all` and `none`; the
question is answered, not crashed on. `min`/`max` answer the *first* extremum, so a program
that wants "the earliest one" gets it without a tie-break. `lower_bound` is the shape that
turns "how many are at most k" into one call, and `upper_bound - lower_bound` is a count of
equal elements in a sorted slice. `search_by` is the text and record form: it takes the same
comparator `sort.sort` takes, so one `&strings.less` serves both.

---

## 9. `std/sort`

```dux
pub fn sort<T>(xs: []T, before: fn(T, T) -> bool)     // stable bottom-up merge sort
pub fn sort_ascending<T: Ord>(xs: []T)                 // the same, ordered by `Ord.less`
pub fn sorted<T>(xs: []T, before: fn(T, T) -> bool) -> []T   // Owned: a sorted copy
pub fn sorted_ascending<T: Ord>(xs: []T) -> []T              // Owned: a sorted copy
pub fn is_sorted<T>(xs: []T, before: fn(T, T) -> bool) -> bool
pub fn is_sorted_ascending<T: Ord>(xs: []T) -> bool
```

* **In place, on the view.** `sort` writes through the slice it is handed, so
  `sort.sort(grid.slice(), &by_score)` sorts a `List`'s filled prefix and a fixed array
  (`&table`) with equal ease. There is no `List::sort` method (the orphan rule, §3.2), and
  the slice *is* the interface.
* **Stable, always, both builds.** Bottom-up merge sort: runs of 1, 2, 4… merged into one
  scratch span `make(T, xs.len())` from the `context`, copied back each pass, and `del`'d
  before the return — so a sort allocates once, frees once, and reports no leak. It is
  `O(n log n)` with no worst case, which matters more than the constant does here.
* **Two bodies, not one wrapped in the other**, because neither half of the pair can be
  handed to the other: the address of an instantiated generic does not parse, and a trait
  method has no address at all (§3.2). `sort_ascending<T: Ord>` carries the same merge loops
  reading `xs[at].less(x)`. `sorted_*` is `make` + copy + `sort*`.
* **`before` is a strict order**: `before(a, a)` is false, which is what `Ord.less` is too.
  `sort` never calls it with equal elements in the second position of a stable pair, so a
  comparator written as `<=` gives a wrong answer rather than a crash — documented next to
  the signature.
* **Descending is the caller's comparator**: `&strings.greater`, or a named
  `#[no_context] fn heavier(a: T, b: T) -> bool { return a > b }`. There is no
  `sort_descending<T>`, because a second bound-driven body would be another copy of the
  merge loops for a two-line comparator.
* Sorting fewer than two elements returns without touching the `context`.

---

## 10. `std/algo`

```dux
pub fn for_each<T>(xs: []T, visit: fn(T))
pub fn sum<T>(xs: []T) -> T                         // 0 for an empty slice
pub fn product<T>(xs: []T) -> T                     // 1 for an empty slice
pub fn map<A, B>(xs: []A, into: *List<B>, turn: fn(A) -> B)
pub fn keep_if<A>(xs: []A, into: *List<A>, keep: fn(A) -> bool)
pub fn keep_map<A, B>(xs: []A, into: *List<B>, turn: fn(A) -> Option<B>)
pub fn reduce<A, B>(xs: []A, start: B, fold: fn(B, A) -> B) -> B
pub fn reverse<T>(xs: []T)
pub fn rotate_left<T>(xs: []T, by: usize)           // by 0 or by len leaves it alone
pub fn fill<T>(xs: []T, value: T)
pub fn copy_into<T>(from: []T, into: []T) -> usize   // the count written: min of the two
pub fn dedup<T>(xs: []T) -> usize                   // sorted input, `==`; the new length
pub fn rows<T>(grid: []T, width: usize, into: *List<[]T>)
pub fn swap<T>(xs: []T, a: usize, b: usize)
```

* **Output goes to a `*List` the caller owns** (R2). `map`/`keep_if`/`keep_map` push into
  `into`; nothing is returned, so nothing is silently allocated. The caller's pattern is
  three lines: make the list, call, use and destroy.
* **`sum` and `product` answer the type's own zero/one for an empty slice** — written
  `total: T = 0` in the body, which is exactly the untyped-literal adoption the checker
  already gives a generic (§3.1).
* **`dedup` returns a length, it does not shrink the view.** A slice carries no capacity, so
  there is nothing to resize; `xs[0..dedup(xs)]` is the deduplicated view, and requiring
  sorted input is what makes it `O(n)` without a set.
* **`rows` is the 2-D idiom**: a `[]T` plus a width is the grid, and `rows` hands out
  `[]T` views of each row — no copy, no `Grid` type. `at(y, x) = y * width + x` stays the
  caller's one line; `Grid<T>` is §16.
* **`for_each`'s callback cannot print a number**, because printing a number allocates and
  `#[no_context]` forbids allocation (§3.2). `for_each` is for writing through pointers,
  calling C, or feeding a `Buffer`; a program that prints a slice prints in a `for`.

---

## 11. `std/math`

`std/math` today is one `sqrt` and a `#[link]`. It becomes the numeric toolbox.

```dux
pub fn sqrt(x: f32) -> f32                 // existing
pub fn sqrt_f64(x: f64) -> f64             // the C `sqrt`, by #[c_name]
pub fn abs<T>(v: T) -> T                   // `if v < 0 { return 0 - v }`
pub fn sign<T>(v: T) -> i32                // -1, 0, 1
pub fn clamp<T>(v: T, low: T, high: T) -> T
pub fn wrap<T>(v: T, modulus: T) -> T      // always in [0, modulus): the AoC ring
pub fn pow<T>(base: T, exponent: u32) -> T // by squaring, wraps like the type
pub fn gcd(a: i64, b: i64) -> i64          // never negative
pub fn lcm(a: i64, b: i64) -> i64          // 0 if either is 0
pub fn extended_gcd(a: i64, b: i64) -> (i64, i64, i64)   // (gcd, x, y) with a*x + b*y = gcd
pub fn chinese_remainder(r1: i64, m1: i64, r2: i64, m2: i64) -> Option<(i64, i64)>
pub fn isqrt(v: i64) -> i64                // the largest i64 whose square is <= v
pub fn is_prime(v: i64) -> bool
pub fn factors(n: u64, into: *List<u64>)   // prime factors, ascending, with multiplicity
pub fn factorial(n: u32) -> i64
pub fn choose(n: u32, k: u32) -> i64
```

* **`wrap` is the modulo AoC arithmetic wants**: `-1 % 5` in C and Dux is `-1`, and a
  ring index of `-1` is the last cell, not a trap. `wrap(v, m)` is
  `let r = v % m` then `if r < 0 { r + m }`, in a generic body, so it serves every whole
  number type. (It is `wrap`, not `mod`, because `%` already means the other thing.)
* **`chinese_remainder`** answers `(r, m)` with `x ≡ r (mod m)`, `m = lcm(m1, m2)`, or
  `None` when the two congruences disagree. This is the "find the timestamp" step two or
  three puzzles a year ask for, and it is twelve lines with `extended_gcd`.
* **`factorial`/`choose`/`pow` wrap silently**, like every other multiplication in Dux
  (§3.1). They are for the small `n` an AoC input uses; the doc comment says where `choose`
  stops being exact (`n = 34` for `i64`).
* **`isqrt`** is Newton with one final correction step, so `isqrt(x*x + 2x)` is exact for
  every `i64` an input can carry — `sqrt(v as f64) as i64` is not, and that bug is a classic.

---

## 12. What the compiler must learn first

### 12.1 `[]u8` and `string` cross with a written `as`

A `string` is a `{ data, len }` view over bytes and `[]u8` is the same shape; LLVM lowers
both to the same struct today (`lower.rs`, `DuxType::Slice(_) | DuxType::Str => …`). Only
the *count* needs to travel, so the cast is a rebuild of the view from its own two words —
no copy, no `strlen`.

* `convert` in codegen gains one case: view↔view where one side is `Str` and the other is a
  `[]u8`. Both directions.
* It stays a **written** `as`: no implicit coercion, so a program says when it stops caring
  about element type. `[]u32 as string` remains refused; the element must be `u8`, because
  that is the only element whose bytes are the text's bytes.
* Unblocks: `Buffer::text()` without a NUL and without losing interior NULs; `fs.read`
  keeping the byte count; `strings.Buffer.bytes()`; a program reading a binary file as text
  and back.
* Pinned by `tests/e2e/bytes_and_text/bytes_and_text.dux`: build bytes, cast to text, cast back, and print
  the two lengths and a byte read out of the middle — plus a text with an embedded NUL,
  whose length after the round trip is the whole length.

### 12.2 `duxc run` gives the program its stdin

`dux_driver::run` sets `.stderr(inherit)` and lets stdin default to null. One line makes
`duxc run solution.dux --release < input/day1.txt` work, which is how an AoC program gets
its input. The program's exit code and stdout already travel back unchanged.

### 12.3 The e2e harness learns two more directives

* `//@stdin <path>` — feed that file to `duxc run`, whose child now inherits it.
* `//@cwd <dir>` — run the program with that directory (under `tests/e2e/`) as its working
  directory, so `fs.read_lines("input.txt")` reads a checked-in fixture by a short name and
  a program that writes scratch writes it there too.

Both are read by `Spec::load` beside the existing `//@args`, and the release-build road
honours them like it honours `//@args`.

### 12.4 A receiver written bare as `self` carries its own record

`function` gives a method's `self` the record it belongs to; the *instantiation* path
(`generic_method` → `read_body`) only asked the written type, and a value receiver is
written as the bare word `self`, which names no type — so `self` was typed as nothing and
every field of it came back opaque. It hid behind an opaque type that unifies with anything,
until `make(T, n)` — the one place that inspects an argument's kind rather than unifying it —
said `make counts elements, and <opaque> is not a number`.

* The checker now carries the record being instantiated and binds a bare `self` to it,
  pointed at or not exactly as the receiver was written. A pointer receiver already worked,
  which is why `List::grow` was fine and a value receiver reading `self.count` was not.
* Unblocks: every value-receiver method that reads a field of a generic record and
  allocates — `HashMap::keys`, `HashMap::values` — and gives the checker a real type for
  `self.items[at]` instead of one that agrees to anything.
* Pinned by `prelude_collections`, which is the fixture that found it.

---

## 13. The use case, end to end

This is `tests/e2e/aoc_calibration/aoc_calibration.dux`, the integration proof for the whole library: a
puzzle input in a file, one line of it read from stdin too.

```dux
package main

import "std/fs"
import "std/strings"
import "std/search"
import "std/sort"

fn main() {
    if Some(book) := fs.read_lines("input.txt") {
        total: i64 = 0
        scores := List<i64>.new()
        for line in book.slice() {
            parts := strings.split_whitespace(line)
            if Some(first) := parts.get(0) {
                total += strings.parse_i64(first).unwrap_or(0)
            }
            scores.push(strings.count_matches(line, "]") as i64)
            parts.destroy()
        }
        sort.sort_ascending(scores.slice())
        high := search.max(scores.slice()).unwrap_or(0)
        middle := scores.slice()[scores.len() / 2]
        println($"total={} count={} high={} median={}", total, scores.len(), high, middle)
        scores.destroy()
        book.destroy()
    }
}
```

The shape to note: one `Lines` owning the file, one `List` owned by `main`, one `List` per
line destroyed before the next line, no `+` in the loop and therefore no unfreeable
temporary, and the type arguments left to inference (`sort.sort_ascending(scores.slice())`)
because a qualified call cannot carry them (§3.2).

---

## 14. Testing

Per the repository rule: every step is unit-tested where it can be, and end to end a `.dux`
file compiles, runs, and its stdout is pinned.

### 14.1 e2e fixtures (`tests/e2e/`, each with a pinned `.expected`)

| fixture | pins |
|---|---|
| `bytes_and_text` | `[]u8 as string` and back, embedded NUL, lengths, one no-copy round trip |
| `prelude_unwrap` | `Option::unwrap`/`expect`, all seven `Result` methods |
| `prelude_unwrap_traps` | `unwrap` of a `None` stops the program and names its line (`//@exit`, `//@stderr`) |
| `prelude_collections` | `first`/`last`/`push_all`/`remove`/`reverse`, `HashMap::remove`/`keys`/`get_or` |
| `strings_text` | order, scanning, `find_from`, `find_last`, `count_matches`, byte classes |
| `strings_runes` | `rune_count`/`for_each_rune` over text with a 3-byte and a 4-byte rune, and a short sequence |
| `strings_trim` | `trim*`, `trim_matches`, and that a trim answers a view (same first byte, shorter) |
| `strings_split` *(exists, grows)* | `split_whitespace`, `split_matches`, empty parts and runs |
| `strings_buffer` | `Buffer` growth, `push_rune`, `push_int` incl. `i64::MIN`, `text()` after growth, `join`, `replace`, `repeat`, `to_upper`/`to_lower` |
| `strings_parse` *(exists, grows)* | the whole parse family, radix 2/16, overflow → `None`, `is_number`, `numbers`, floats |
| `fs_lines` | `//@cwd` a checked-in input file: `read_lines`, `size`, `get`/`slice`/`text`, `destroy`, and a missing file answering `None` |
| `fs_paths` | `dir`/`base`/`stem`/`extension`/`join` on absolute, relative, dotted and empty paths |
| `fs_stdin` | `//@stdin` a file: `read_stdin_lines`, count and sum of the numbers in it |
| `search_slices` | every `search` function, on an empty slice, a hit, a miss and duplicates |
| `search_binary` | `binary_search`, `lower_bound`, `upper_bound`, `search_by` on text |
| `sort_slices` | `sort` with a comparator on records and on text, `sort_ascending` on numbers, stability by a second sort, `is_sorted`, `sorted` owns a copy, 0/1/2/7-length inputs |
| `algo_slices` | every `algo` function, incl. `dedup`'s returned length, `rotate_left` by 0 and by len, `rows` over a 7-wide grid |
| `math_numbers` | `abs`/`sign`/`clamp`/`wrap` (negative dividend), `pow`, `gcd`/`lcm`, `extended_gcd`'s identity, `chinese_remainder` incl. the disagreeing pair, `isqrt` at the square and one past, `is_prime`, `factors`, `factorial`, `choose` |
| `aoc_calibration` | §13: a puzzle input read from a file, two answers printed, plus `//@stdin` for the third |
| `traits`, `std_traits`, `hashmap_keys`, `prelude_options`, `impl_argument` | a trait of the program's own and the four the prelude brings: dispatch, defaults, `Self`, a qualified call, `std` ordering and keying a type it has never heard of, `Option`/`Result` answering `Eq`/`Ord`/`Key`, a parameter written `impl Trait` |
| `no_trait_impl`, `hashmap_without_key`, `sort_without_ord`, `impl_argument_unanswered`, `bound_not_satisfied`, `impl_does_not_answer_trait`, `ambiguous_trait_method`, `orphan_trait_impl`, `trait_object_is_reserved` | the refusals, each pinned to its code: E0300 (nothing answers the trait, at the call), E0301, E0303, E0304, E0306, and the reserved word as E0005. E0302 — one `impl` of a trait for a type, written twice — is whole-program and is pinned by the Rust-side tests instead |

Every fixture runs in both the debug and the release build (the harness's release road), so
an algorithm that differs under `-O2` is caught. Fixtures that build a `List` or a `string`
`destroy`/`del` it, so the debug allocator's exit report stays silent — and `//@stderr
empty`-style pinning catches a library function that leaks on the caller's behalf.

### 14.2 Rust-side tests

* the cast case in `dux_codegen`'s IR tests: a `[]u8 as string` lowers to a view of the same
  data and length, with no `strlen` call in the module.
* `dux_driver::run` hands the child the parent's stdin (a fixture that echoes stdin).
* the harness reads `//@stdin` and `//@cwd`, and a missing sidecar is an error, not a
  silently-empty run.

### 14.3 `#[test]` functions

`std/*_test.dux` files written in Dux, run by `duxc test`, holding the table-driven cases
that would be too many fixtures: the byte classes over a byte range, `parse_*` over the
boundary strings, `wrap`/`gcd`/`isqrt` at their edges. `duxc test` already fails a test that
holds memory at exit, which is the cheapest leak audit the library can have.

---

## 15. Order of work

Each step is one commit, green (`cargo test`, whole corpus, both builds) before the next.

| # | step | proofs added |
|---|---|---|
| 0 | this document | — |
| 1 | the two compiler enablers: view↔text cast, stdin for `duxc run`, harness `//@stdin`/`//@cwd` | `bytes_and_text`, `stdin_reaches_the_program`, `run_from_a_directory`, driver tests |
| 2 | prelude: `Option`/`Result` methods, `List` methods, `HashMap` methods | `prelude_unwrap`, `prelude_unwrap_traps`, `prelude_collections` |
| 3 | `std/strings`: order, questions, byte classes, trim, rune walk, `#[no_context]` where it applies | `strings_text`, `strings_runes`, `strings_trim` |
| 4 | `std/strings`: `split_whitespace`, `split_matches`, `Buffer`, `join`, `replace`, `repeat`, case | `strings_split`, `strings_buffer` |
| 5 | `std/strings`: the parse family, `parse_radix`, `is_number`, `numbers` | `strings_parse` |
| 6 | `std/fs`: `Lines`, `read_lines`, `size`, `append`, path text, `read_stdin*`, `read` keeping NULs | `fs_lines`, `fs_paths`, `fs_stdin`, `aoc_calibration` |
| 7 | `std/search` | `search_slices`, `search_binary` |
| 8 | `std/sort` | `sort_slices` |
| 9 | `std/algo` | `algo_slices` |
| 10 | `std/math` | `math_numbers` |
| 11 | `docs/status.md`, `README.md`, and the DESIGN.md decision entries (D34 the cast, D35 the library's rules, D36 the run-stdin and harness directives); delete nothing from `todo.md` | corpus still green |

---

## 16. Roadmap past this document

| module | why it will be asked for | shape it will take |
|---|---|---|
| `std/set` | "have I seen this cell" is half of day 6 | `HashSet<K>` over the prelude's probe, so `remove` learns what `HashMap::remove` learned |
| `std/deque` | BFS without an `O(n²)` `pop(0)` | a ring over `make(T, n)` with head/tail, `push_back`/`pop_front` |
| `std/grid` | the map is 2-D more often than not | `Grid<T> { cells: []T, width }`, `at(y, x)`, `neighbours(y, x, into)` — `algo.rows` is the seed |
| `std/graph` | shortest path, flood fill, reachability | `bfs<K>(start, neighbours, visit)` and `dijkstra<K>(.., cost, into_distances)` over `HashMap<K, i64>`, all callbacks `#[no_context]` |
| `std/path` | `join` has opinions, and Windows will arrive | separator as data, `normalize`, `extension` families moved out of `fs` |
| `std/rand` | seeded shuffles for testing, and one puzzle per year really does want it | xorshift/splitmix64 in a record the caller owns — never global state |
| `std/fmt` grows | `{:>8.2}` and column output for a report | format holes in the language first (D29's note says holes are compiler work) |
| argv for `main` | `duxc run day4.dux -- input.txt` | the language item: `fn main(args: []string)`, which DESIGN OPEN-11 already half-opens |
| iterator machinery | `map`/`filter` chains would replace `into: *List` | the loop is in (D43): `for item in walk` walks anything whose `next()` answers `Option<T>`, and `List.iter()` is the first walk. What is missing is the `trait Iterator<Item>` a generic function would bound on — bounds cannot yet carry a type (`docs/traits.md` §6.8) — and the adapters are records over that bound |

---

## 17. Questions for the owner

1. **`std/algo` as a name.** `strings`, `threads`, `math` are words; `algo`, `fs`, `fmt` are
   abbreviations already in the library. `std/algo` matches the second camp and is short.
   Alternatives: `std/series`, `std/sequence`. One word decides it.
2. **`parse_int` vs `parse_i32`.** §6.6 keeps both, which is two names for one read. If the
   house prefers one, `parse_int` is the one in the corpus and the one `docs/status.md`
   records as shipped (D32), so `parse_i32` is the name to drop.
3. **`Option::unwrap`'s panic text.** `unwrap of a None` is what the runtime says today.
   A message naming the file and line is the runtime's job (it already knows: `panic`
   reports its own site); does the library's message also want a reason for `unwrap`, which
   only `expect` can carry?
4. **`Lines` vs a second return value.** `read_lines` could return `Option<(string,
   List<string>)>` — one owned text and one owned list, two `del`s instead of one
   `destroy`. The record is friendlier; the tuple is more honest about there being two
   owners. §7.2 chose the record.
5. **Is `std/set` allowed to arrive early?** `HashSet` is the one missing collection that
   makes a day of AoC awkward; §16 parks it, and it can be pulled into this plan on request.
