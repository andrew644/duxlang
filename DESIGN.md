# Dux — Design Document

Status: **decisions resolved 2026-11-23.** The blocking questions from the review round are
answered and recorded in [§12 Decision log](#12-decision-log); what is left is listed in
[§13 Open items](#13-open-items). The `.dux` files in [`example/`](example/README.md) are
**normative for surface syntax**: where this document and `example/*.dux` disagree, the
examples win.

---

## 1. Vision

Dux is a small, statically typed, AOT-compiled systems language **for games and game
engines**: manual memory through an implicit allocator context, no GC, no runtime, no borrow
checker, C ABI compatible, compiled through LLVM 23.

Four headline features:

1. **Rust-shaped sum types.** One `enum` keyword with per-variant payloads and `match`, plus
   `Option<T>` / `Result<T, E>` predeclared as ordinary enums. Optional and error handling are
   language-shaped, not stdlib-shaped.
2. **Zig-style C interop.** `c_import sdl { include: "SDL2/SDL.h", }` and the declarations are
   *there* — no binding files, no committed codegen, no separate build step. Header-only
   libraries work.
3. **Odin's implicit `context`.** `make`/`makes`/`free` and every allocating stdlib call take a
   hidden context parameter; rebind `context` to point a subsystem at an arena.
4. **Honest numerics.** Rust-family widths (`i8…i128`, `u8…u128`, `isize usize`, `f16…f128`),
   implicit conversion only when it is provably lossless, and distinct `c_int` / `c_long` /
   `c_char` / `c_long_double` types so a platform ABI surprise is a type error.

### 1.1 Non-goals (v1)

Each of these is a language in disguise; they are out, not "out for now":

- No borrow checker, no ownership analysis, no lifetimes. Dangling pointers are the user's
  problem, as in Odin and C.
- No GC, no runtime, no `async`/`await`, no green threads, no scheduler.
- **No metaprogramming.** No Zig-style comptime interpreter, no code that runs types. Const
  evaluation is constant folding + `when` + `const` generic parameters, full stop.
- No C++ headers, no name mangling reimplementation, no template parsing. C only.
- No traits / typeclasses / interfaces. Generic bodies are checked symbolically and
  substituted monomorphically.
- No exceptions, no unwinding, no `catch`. `panic` traps (see D14).
- No hot reload, no self-hosting bootstrap. The reference implementation stays in Rust.
  **Incremental compilation left this list with D56.** It was listed because a build that
  remembers things looks like a language in disguise; what it actually changes is which work the
  compiler repeats, never what a program means. The plan and the numbers are in
  [`docs/incremental/README.md`](docs/incremental/README.md).
- No `unsafe` keyword. With no borrow checker there is no checker to switch off; the pointer
  type system already carries the guarantees we are willing to make.

---

## 2. Toolchain (measured on the dev box, 2026-11-23)

| Component | Status | Notes |
|---|---|---|
| LLVM | **23.1.5** + **`llvm-devel` installed** | `libLLVM-23.so`, static libs, headers, `cmake` files in `/usr/lib64/llvm23` |
| clang | **23.1.5** + **`clang-devel` installed** | `libclang.so.23.1` + `/usr/include/clang-c/*.h` → libclang C API usable |
| lld | **23.1.5 installed** | available for cross / wasm linking later |
| Rust | 1.100.0 / cargo 1.100.0 | implementation language |
| `inkwell` | **0.11.0 publishes an `llvm23-1` feature set** | the LLVM-23 binding we want |
| `llvm-sys` | **231.0.2** (LLVM 23) | inkwell's backend; exact major match with the installed LLVM |
| crates access | sparse index + `static.crates.io` reachable; `crates.io` REST API returns 403 from this box | `cargo fetch`/`build` work, `cargo search` does not |
| odin, zig | not installed | nothing to A/B against locally |

Consequences, all decided:

- **`[Q09]` → link libLLVM.** `dux_codegen` uses `inkwell` with feature `llvm23-1` (which
  pulls `llvm-sys 231`). Pass manager, `TargetMachine`, `DIBuilder` and static-asm are then
  available, and `ADMIN.md` requests are satisfied. Textual IR survives only as an
  `--emit=ir` *debug output*, not as a build strategy.
- **`[Q10]` → libclang.** `dux_cinterop` drives the libclang C API (`clang-sys`,
  `CXIndex`/`CXTranslationUnit`/`CXCursor`) and reads size/align/offset/bitfield metadata out
  of clang rather than re-deriving layout. `clang -Xclang -ast-dump=json` stays useful as a
  golden-file input for unit tests of the `CDecl` layer.
- `llvm-config` resolves on `PATH` (`/usr/bin/llvm-config` → 23.1.5), so `llvm-sys`'s build
  script finds the right LLVM; `LLVM_SYS_231_PREFIX` is the escape hatch.

---

## 3. Front end

### 3.1 Source model

- File extension `.dux`. **A package is a name a file writes for itself**: `package game.render`
  on the first line, and the dots belong to the reader — `game.render` is one package, not a
  `game` that contains a `render`. A file that writes no header is in `package main`.
- **A program is gathered, not loaded.** A build reads the entry file's directory and every `.dux`
  file beneath it, and the packages those files name are the packages it knows; `--deps=<dir>`
  (repeatable, and `dux.mod`'s `[deps]`) names more roots. Two roots holding one package name hold
  **one** package written in two files, not a shadow. `std` is reserved: a program that writes
  `package std` or `package std.anything` is refused, because that name is the standard library's
  to give.
- `import std.strings` is a **visibility** declaration, not a file load: the package was read with
  the rest of the program, and the import says whose open names this file may reach and under what
  word — `strings.split(..)`. `import std.strings as text` binds `text` instead, **in the file that
  wrote it and nowhere else**: an alias is one file's shorthand for a package the whole program
  knows, and a second file writing that word is refused rather than quietly reaching a name its own
  file never asked for. A package's own word is always there for that package's own files — inside
  `std.strings`, `strings.less(..)` means the function written below it — and the package a program
  is built from needs no word at all, because its names are the top of the program. Importing a
  package the program cannot see is an error that names every root it looked in.
- Entry point: `fn main()`. `fn main() -> i32` is also accepted. A freestanding `_start`
  mode is a post-v1 concern. `[OPEN-11]`
- UTF-8 source, LF or CRLF. Identifiers are ASCII alnum + `_` in v1. `[OPEN-12]`
- **Unsupported ≠ invalid.** `E0007` means "valid Dux that this build cannot compile yet";
  it is always a milestone gap with a note, never a verdict on the syntax. Syntax errors are
  `E0005`/`E0006`/`E0008`. `duxc check example/hello/hello.dux` prints `no errors: …` while a file that
  only needs M4 features prints `E0007` for each unlowered construct.
- **Prelude.** `std.prelude` is imported implicitly into every file: `Option`, `Result`, `List`,
  `String`, `HashMap` and the inherent methods on primitives (`len`, `push`, `unwrap`, …). It is
  ordinary Dux source, not compiler magic, apart from the two predeclared enums in §4.5.
- **Comments are trivia, and both spellings of them.** `//` runs to the end of its line and
  `/* */` runs over as many lines as it takes, holding another `/* */` inside it, so a block of
  code may be commented out without editing the comments it contains. Neither is a string: a
  quote inside a comment is comment, and a slash inside a string is text. A `/*` whose `*/`
  never arrives is `E0009`, said once at the `/*` that opened it, and the rest of the file is
  read as comment so everything before the mistake is still checked. A newline written inside a
  `/* */` is still a newline: it ends the statement it sits in, exactly as one written outside
  a comment would. The formatter keeps every comment, and keeps a `/* */` line for line — it
  moves the block to the indentation of the code around it and leaves the lines beneath it where
  they stood beside the `/*`.
- **A blank line belongs to the program, and the formatter keeps it.** A blank line between two
  statements, two fields, two variants or two arms says where one piece of work stops and the
  next starts; the formatter writes it back where it was, so a comment above the gap stays
  above it and a comment below the gap stays below. A run of blank lines is one blank line
  written several times, and a block keeps no blank line at either end of it.
- **No significant whitespace, and no required semicolons.** A statement ends at a newline, at
  `;`, or at the enclosing `}`; `;` is accepted and is *required* to separate clauses that share a
  line (a `for` header, two statements on one line). The lexer records only "a newline preceded this
  token"; the parser decides at statement boundaries, so an expression may always break after an
  operator (`x := 1 +` / newline / `2` is one statement). `,` separates `for` clauses and `match`
  arms; `,` or newline separates fields inside `{}` bodies.

### 3.2 Surface syntax — normative

Every construct below appears in a file in [`example/`](example/README.md), which is the
review artifact. `example/fizzbuzz/fizzbuzz.dux` is the owner's own anchor sample.

```dux
package main

struct Vec3 { x: f32, y: f32, z: f32 }

enum Shape {                                   // one keyword, payloads per variant
    Circle(f32),
    Rect { w: f32, h: f32 },
    Empty,
}

fn area(s: Shape) -> f32 {                     // single return value
    return match s {
        Shape::Circle(r)     => 3.14159265 * r * r,
        Shape::Rect { w, h } => w * h,
        Shape::Empty         => 0.0,
    }
}

fn load(name: string) -> Result<Shape, string> { // parameterised error, no global error set
    match parse(name) {
        Ok(s)  => return Ok(s),
        Err(e) => return Err($"cannot load {name}: {e}"),   // match + return says the whole walk
    }
}

fn main() {
    arena := mem.Arena.new(64 * 1024)
    defer arena.destroy()
    context = arena.ctx()                      // hidden allocator parameter, Odin-style
    println($"area={}", area(Shape::Circle(1.0)))
}
```

Summary of the surface (details and rationale in `example/README.md`):

| area | spelling |
|---|---|
| declaration | `fn name(a: T) -> R { }`, `struct S { }`, `enum E { A, B(T) }`, `type A = B`, `const` (compile time), `global` (storage) |
| tables | `const WORDS: [u32, 3] = [1, 2, 3]` and `global SCRATCH: [u8, 4] = [0 # 4]` — an array is a value, so it is a `const` too (D31) |
| binding | `x := e` inferred · `x: T = e` explicit · `x: T` zero-initialised · `x = e` assigns (no `let`, no `mut`: bindings are mutable) |
| arguments | `pow(5, 2)` · `pow(base=5, exponent=2)` — a name says which parameter a value stands for, and stands where that parameter was written (D46) |
| defaults | `fn log(m: string, n: i64 = 1)` · `log("hi")` — the last parameters may be written with what they stand for, and a call leaves them out (D47) |
| field defaults | `struct Size { width: i32 = 8 }` · `Size {}` — a `struct` field may be written with what it stands for, and a record value leaves it out; a field written without one is owed at every value |
| generics | `fn f<T>`, `struct P<A, B>`, `enum Either<L, R>`, `fn zeros<const N: usize>()`, call `zeros<4>()` |
| methods | `impl S { fn m(self) -> R, fn set(self: *S, …) }`, call site auto-`&` for pointer receivers |
| pointers | `&x` address-of, `*p` load/store, `p.field` auto-deref, `p + 1` arithmetic, `rawptr` untyped |
| optionality | `*T` never null; `Option<*T>` is the only nullable pointer; `None` is the only null |
| reaching through | `found().?name` · `found().?deep.?value` — what follows `.?` is walked only when the `Option` holds something, and the chain answers with an `Option` (D48) |
| standing in | `total := found().?value ?? 0` · `first() ?? second() ?? 0` — what was written after `??` stands in for an `Option` that holds nothing, and is read only then (D49) |
| propagation | `x?` unwraps an `Option`/`Result` where it stands and hands the failure back out of the function; `or else` and friends remain unwritten |
| patterns | condition position takes a pattern: `if Some(x) := opt { }`, `for Some(node) := cursor { }` — runs on match, binds the payload, else falls through |
| aggregates | `[T, N]` array (value), `[]T` slice `{ ptr, len }`, `&arr`, `&arr[a..b]`, `(A, B)` tuple |
| control flow | `if`/`else if`, `for cond` (a `bool` loop — there is no `while`), `for init, cond, step`, `for v in xs`, `for i, v in xs`, `for item in walk` (anything that hands out one item at a time, D43), `for _ in 0..n`, `for _ in 0..=n`, `for { }` / `loop`, `break`, `continue`, `defer` |
| expressions | `match` and `if … else` are expressions in value position, statements elsewhere |
| bitwise | `a & b` meet · `a \| b` join · `a ^ b` differ · `~a` turn over · `a << n` / `a >> n` step — whole numbers only, and tighter than the comparisons (D30) |
| operators | on the built-in types every operator keeps the rules the lattice gives it (D30); on a `struct` or `enum` it is answered by an `impl` of its trait — `Add<Rhs, Out>` … `Neg`, `Eq.same` for `==`/`!=`, `Ord.less` for the ordering (D40) |
| sum types | `match v { E::A => …, E::B(x) => …, 1..=3 => …, x if x < 0 => …, _ => … }` |
| numbers | `1_024` decimal · `0xff_00` hexadecimal · `0b11011` binary · `_` spaces the digits — an integer literal is untyped until it meets a type (D44) |
| strings | `"…"`, `r"…"`, `c"…"` (NUL-terminated), `$"…{}…{name}…"` interpolation — and a text wearing `#` marks (`r#"…"#`, `c#"…"#`, `$#"…"#`, `r##"…"##`, …) is written exactly as it reads, runs over lines and holds quotes, the count saying what closes it (D54); `+` allocates |
| conversion | implicit iff lossless; otherwise `expr as T`, always written |
| attributes | `#[repr(C)]`, `#[no_context]`, `#[cc("stdcall")]`, `#[link(name = "m")]`, `#[test]` |
| C import | `c_import ns { include: "h", link: "…", flag: "…", pkg_config: "…", define: "NAME" = "1", }` plus `extern "C" { … }` |
| packages | `package game.render` at the top of the file · `import std.strings` · `import std.strings as text` · `private fn helper(…)` keeps a name inside the package that wrote it |
| allocation | `make(T) -> *T` and `makes(T, n) -> []T`, both zeroed; `free(owner)` gives back the cell, the run or the text a building built (D55); `List<T>`/`HashMap<K, V>` in stdlib |
| failure | `panic("…")` → print + trap; `Option::unwrap`, `Result::unwrap` panic |

Deliberate deviations from Rust, so nobody is surprised later: no `&`/`&mut` reference types
(one non-null `*T`), no unsized `[T]` (`[]T` is a value), no `impl Trait`/generics-on-traits,
no `Drop` (use `defer`), no `unsafe`, no `match` ergonomics that require deref patterns.

Deferred, additive, and *not* to be invented by the compiler: the rest of the error sugar
(`or else` / `or_return`), integer-backed `enum` with discriminants for C enums and bitflags, indexed
format holes `{0}`, format specs (`{:>8.2}`), bit fields, C `union`.

### 3.3 Grammar sketch (EBNF-lite, v1 surface)

```
file        := ("package" dotted)? (import | decl)*
package     := "package" Ident ("." Ident)*        // one name; the dots are for the reader
import      := "import" dotted ("as" Ident)?       // a package name, never a quoted path
decl        := fn | struct | enum | type_alias | const | global | impl | extern_block | namespace
namespace   := attr+ "namespace" Ident ";"          // attr+ must name a C header or a link
privacy     := "private"?                           // every top-level declaration and field
attr        := "#" "[" Ident ("(" args ")")? "]"
fn          := attr* "fn" Ident ("<" params ">")? "(" params ")" ("->" type)? block
impl        := "impl" type "{" fn+ "}"
struct      := "struct" Ident ("<" idents ">")? "{" (Ident ":" type ",")* "}"
enum        := "enum" Ident ("<" idents ">")? "{" variant ("," variant)* "}"
variant     := Ident ("(" type ("," type)* ")" | "{" fields "}")?
binding     := Ident ":=" expr | Ident ":" type ("=" expr)? | "global" Ident ":" type "=" expr | "const" Ident ":" type "=" expr
cond        := expr | pattern ":=" expr              // if / for accept a pattern condition
type        := "*" type | "[]" type | "[" type ";" expr "]" | Ident ("<" types ">")? | "(" types ")" | "fn" sig
stmt        := binding | expr | "return" expr? | "defer" stmt | "break" | "continue" | block | attr_item
for         := "for" (cond | c_for | iter | iter_indexed)? block
c_for       := binding "," expr "," expr            // for i := 1, i <= 100, i += 1
iter        := pattern "in" expr                     // for v in xs
iter_index  := Ident "," pattern "in" expr           // for i, v in xs
iter_range  := pattern "in" expr (".." | "..=") expr // for _ in 0..n
match       := "match" expr "{" (pattern ("if" expr)? "=>" (expr | block)) ","* "}"
pattern     := Ident ("::" Ident ("(" idents ")" | "{" fields "}")?)? | "_" | literal | range | ".."
```

### 3.4 Error tolerance

The parser never panics and always produces an AST containing `Error` nodes, so `dux check`
and the LSP report more than one error per file. Every node carries a `Span` (32-bit `FileId`
+ 32-bit packed offset/len). Parsing is one-pass recursive descent, arena-allocated, no
backtracking beyond a two-token `peek`. Immutable AST in arenas is a paid-for consequence of
**LSP being a stated goal** (D23): hover/goto/diagnostics need re-queryable nodes.

---

## 4. Type system

### 4.1 Primitives

| Dux | LLVM | Size | Notes |
|---|---|---|---|
| `bool` | `i1` (`i8` at ABI edges) | 1 | invalid states are UB |
| `u8 u16 u32 u64 u128` | same | 1/2/4/8/16 | |
| `i8 i16 i32 i64 i128` | same | ″ | |
| `usize isize` | `i64`/`i32` per target | ptr | |
| `int uint` | alias of `i32`/`u32` | 4 | **decided: `int` = `i32`**, matches C `int` and LLVM expectations |
| `f16 f32 f64 f128` | `half float double fp128` | 2/4/8/16 | C `long double` is `c_long_double`, not `f128` |
| `rune` | `i32` | 4 | distinct Unicode code point type |
| `rawptr` | `ptr` | ptr | opaque, no arithmetic until cast |
| `string` | `{ ptr, len }` | 16 | immutable UTF-8 view, no NUL |
| `never` | `void` | 0 | bottom type: `panic`, `return`, `loop` without break |

- **Conversions (D17).** Implicit exactly when the destination's value set is a superset of
  the source's: `i8→i16/i32/i64`, `u16→i32`, `u32→i64`, `f32→f64`, `u32→usize` on LP64, etc.
  Never implicit: signed→unsigned (negatives), narrowing, and *anything* to or from a `c_*`
  type or a distinct newtype — `c_long → i64` is written `x as i64` even when both are 8 bytes,
  because that is where LLP64 and 32-bit `time_t` corruption hides.
- Integer literals are untyped constants that unify with any integer type whose range holds
  them, then default to `i32` (float literals default to `f64`). Constants keep their
  untyped-ness through arithmetic, so `KI + 1` adapts to `usize`.
- A whole number says which base it is written in (D44): decimal, `0x`/`0X` for hexadecimal
  and `0b`/`0B` for binary — `0b11011` is `27` — and `_` may be written between digits to
  space them out (`0b1010_0101`). The base is only how the digits are written: what the
  checker and the machine see is the number, and an untyped literal in any base pours into
  any integer type whose range holds it. A digit the named base cannot hold (`0b102`) is the
  program's mistake and is said where it is written.
- Character literals are untyped integer constants too (`'0'` adapts to `u8` when compared to
  a byte). `[OPEN-13]` confirm `rune` vs `u8` default.
- **Overflow:** trap in debug (`dux run`, default), wrap in release (`--release`), flag
  `-overflow=check|wrap` to override. No separate operator set (`+%` etc.).

### 4.2 Aggregates

- `[T, N]` fixed array: value type, copy is a memcpy, no implicit decay to pointer; coerces to
  `[]T` when passed where a slice is expected.
- `[]T` slice: `{ data: *T, len: usize }`, 16 bytes, no capacity. `&arr`, `&arr[a..b]` and
  `vec.slice()` produce one. Bounds checks in debug builds only (`-bounds-check=on|off|auto`).
- `List<T>`, `String`, `HashMap<K, V>` are **stdlib** types written against `context`, not
  built-in syntax. (Reverses the earlier `[dynamic]T` / `map[K]V` default; see D13.)
- `struct` is nominal by declaration; `type Alias = T` is structural and creates no new type.
  No `distinct` keyword — Rust-style nominality made it redundant.
- `(A, B)` tuples: anonymous, positional access `t.0`, and `-> (A, B)` keeps "one value in,
  one value out" while still returning several things.
- Empty struct is zero-sized; recursion must pass through `*T` or `Option<*T>`, size cycles are
  a hard error.
- Layout attributes: `#[repr(C)]` (required for any struct handed to C), `#[repr(align(n))]`,
  `#[repr(packed)]`. Bit fields: `[OPEN-14]` — needed for C fidelity, syntax unspelled; when
  added, layout is copied from clang metadata, never re-derived.

### 4.3 Pointers, null, optionality

- `*T`: non-null pointer to one `T`. `&x` makes one, `*p` reads/writes, `p.field`
  auto-dereferences, `p + n` arithmetic is allowed (game dev + no borrow checker ⇒ no
  `unsafe` theatre).
- **`Option<*T>` is the only nullable pointer and `None` is the only null literal.** There is
  no `nil`, no null comparison, and no pointer truthiness. Because `None` must be representable
  as an invalid address, the niche optimisation is **not** optional: `Option<*T>` lowers to a
  single pointer word, tag encoded in the reserved address space (`0`, and the all-ones
  pattern). This also covers `Option<enum>` where the variant count fits the spare tag bits.
- `*T` where `T` is `rawptr`-ish or opaque stays 8 bytes; `rawptr` needs an explicit `as *T`.
- `[]T`/`string` with a null `data` and `len == 0` is a legal empty view; that is not null.

### 4.4 Sum types (the flagship)

```
enum Shape { Circle(f32), Rect { w: f32, h: f32 }, Empty }
```

- Layout: `{ tag: T, payload: align(N) [max_size]byte }`, tag defaults to `u16`, overridable
  with `#[repr(u8)]` / `#[repr(i32)]`. `[OPEN-2]` default width vs smallest-fitting inference.
- Variant indices are declaration order, stable per source file.
- `match` must be exhaustive; `_ =>` or an `else =>` tail makes it total. A pattern that
  tests a value inside what a variant carries reaches only part of it, and the rest is owed
  (D42). Non-exhaustive without a wildcard is an error (`E0133`), demotable to a warning by
  flag only.
- Pattern conditions — `if P := e { … }`, `for P := e { … }` — desugar to `match` with a
  non-matching fallthrough arm. They are in v1 because `Option` is the only null, so single
  variant probing is the most common shape in the language. (Owner's syntax, round 2.)
- Checked / unchecked variant access: `v.to(Circle) -> Option<f32>` and
  `unsafe`-free but documented `v.as(Circle) -> f32` (wrong tag = trap). `[OPEN-3]` naming.
- Zero-payload variants do not get a niche of their own (except the `Option`/`Result`
  specialisations), so `enum Shape` above is tag + max payload.
- Nominal identity: two enums with identical variants are different types.
- 256-variant cap under `#[repr(u8)]` is a hard error, never silent widening.
- Payload-less integer-backed `enum` (`enum Flags { Read = 1 }`, C-enum / bitflags base) is
  **deferred by instruction** `[OPEN-4]`. C enums in the meantime import as "distinct integer
  type of clang's chosen width + named constants" (D20).

### 4.5 `Option<T>` and `Result<T, E>`

```
enum Option<T> { Some(T), None }
enum Result<T, E> { Ok(T), Err(E) }
```

- Predeclared in universe scope as *ordinary* enums: same layout rules, same `match` rules, no
  codegen special case beyond the niche in §4.3. `List`, `String` and `HashMap` arrive via the
  prelude (§3.1) and are plain stdlib code.
- **Three ways of walking an `Option` are written, and only three.** `?` unwraps where it stands
  and hands the failure back out of the enclosing function (D11 reversed: the spelling is the one
  that was always meant to be additive). `.?` (D48) reaches *through* instead of out:
  `found().?name` walks what follows the mark only when something is held, and answers with an
  `Option` wherever it stands. `??` (D49) stands *beside* it: `found() ?? 0` answers with what is
  held, or with what was written to stand in, and reads the stand-in only when there is nothing to
  take. `or else`, `or_return`, `or_break`, `or_continue` remain a deliberate later step —
  `[OPEN-5]` which spelling, which milestone.
- **The marks do not cross (D50).** `?` hands back the failure it was handed, so it is written only
  where the enclosing function answers with that same failure — or with one a written `impl From`
  teaches it to become. `?` on an `Option` in a function that owes a failure is refused: a `None`
  carries no reason to hand over. `?` on a `Result` in a function answering with an `Option` is
  refused too, because the reason would be dropped on the way out. Each says so where it is
  written, and names the way out: `??` or a written `match` for the first, a `match` or a `Result`
  answer for the second.
- `Result<T, E>` may carry `E = ()` for fallible-but-stateless operations; no global error set
  exists, so a function that cannot fail never lies about its return type.
- Unused `Result` / `Option` result = **warning** by default, error under `-D unused-result`.
- `unwrap()` / `expect(msg)` panic. `unwrap_or`, `unwrap_or_else`, `map`, `map_err`,
  `and_then` are stdlib methods on the predeclared enums (no traits needed: they are
  monomorphic-per-instantiation inherent impls).

### 4.6 Generics

- Monomorphisation only. Type-check the body once against symbolic parameters, instantiate on
  demand per distinct argument list, cache per instantiation, never codegen an uninstantiated
  generic.
- Syntax `f<T>`, `struct P<A, B>`, `enum Either<L, R>`, call-site inference with explicit
  override (`max<i64>(9, 4)`).
- `const N: usize` parameters are the only value parameters (array sizes, capacities). That is
  the whole comptime story: no type-level computation, no metaprogramming.
- No constraints. An operation that is invalid for a substitution is diagnosed at the
  instantiation site with a "in instantiation of `max<T>` with `T = string`" note. The
  `docs/diagnostics/` corpus is where those messages get pinned down.

### 4.7 Functions, methods, contexts

- `fn name(a: T, b: U) -> R`; no function overloading; the last parameters may be written with what they stand for, which a call may then leave out (D47); `_` parameter means unused. Operators are overloaded on a type of the program's own by implementing its operator trait (D40); `fn` names are not overloaded at all.
- **A definition carries its body, and a blank body says do nothing.** A `fn` written in Dux —
  at the top level or in an `impl` — is written with a block, and a block with nothing in it
  compiles to a function that does nothing and comes back: every call reaches a real symbol.
  A function that promises a value still owes one, so a blank body under `-> i32` is refused
  where the paths run out. A trait reads the same distinction: `fn shout(self) { }` is a
  default that does nothing, `fn shout(self)` with no block at all is the requirement every
  `impl` answers. A function that lives outside Dux is *declared* without a
  body, and only inside an `extern "C" { }` block — a body written in one is refused too, since
  the block has just disclaimed it.
- Methods in `impl` blocks. Receivers: `self` (by value copy) and `self: *T` (pointer). A call
  on an addressable mutable binding auto-takes the address; calling a pointer receiver on a
  temporary is an error. `[OPEN-6]` receiver spelling (`self: *T` vs Rust's `&mut self` vs
  Odin's `^T`).
- Function pointer type: `fn(i32) -> i32`, obtained with `&f`, and written where a value goes
  as a `fn` literal — a closure (D51). Where the place a closure lands in already says what
  it receives, the closure writes neither its parameters nor its answer (D52). A closure
  reads its own parameters and the names of the
  file, never a name of the function that writes it: a captured environment is a heap
  allocation with a lifetime problem, and the value would no longer be one word for C.
  `[OPEN-7]` revisit capture as "struct with data pointer" (fat `fn`).
- **Implicit context (D10).** Every `fn` that (transitively) allocates gets a hidden trailing
  parameter `context: *Context`, where `Context { allocator, location, user }`. `context` is an
  ordinary rebindable name; rebinding is lexically scoped to the enclosing block, and the
  compiler restores the outer value on exit. Functions that never allocate carry no context, so
  they are already ABI-identical to C.
- `#[no_context]` forces the hidden parameter away for anything passed to C as a callback. It
  is an error to allocate in a `#[no_context]` function. This is how the
  context-vs-C-ABI tension (the old `[Q47]` risk) is resolved: opt out at the boundary rather
  than pass up the ergonomic win.
- Calling convention defaults to C. `#[cc("stdcall")]`, `#[cc("thiscall")]` etc. for the Win32
  stragglers.

### 4.8 Memory

- `make(T) -> *T` and `makes(T, n) -> []T`, both zero-initialised, and `free(owner)` — one
  word for the pointer, the view or the text a building built — all reading `context.allocator`
  (D55). No `Drop`, no RAII: `defer free(p)` is the idiom and it is checked for
  the cheap cases (allocation with no `free`/escape in the same block = warning).
- Stdlib allocators: bump/arena (`mem.Arena`), frame allocator, and a **debug allocator**
  (guard pages, double-free detection, per-`dux test` leak table) — enabled by default under
  `dux run`/`dux test`, off in `--release`.
- Slices dangle exactly as much as the user deserves; documented, unchecked. Opt-in
  `-san=address` (LLVM ASan instrumentation) is post-v1. `[OPEN-8]`
- Value semantics everywhere; copying an aggregate is a bitwise copy of its bytes.

---

## 5. C interop (headline feature)

Goal: compile `example/c_interop/c_interop.dux` and nothing else — no generated files, no bindings
crate, no build step the user writes.

```dux
package main

import std.c

c_import sdl {
    include: "SDL2/SDL.h",
    pkg_config: "sdl2",
}

fn main() {
    match sdl.SDL_Init(sdl.SDL_INIT_VIDEO) {            // c_int; the literal adapts to it
        0 => println("SDL ready"),
        _ => println($"SDL_Init failed: {}", c.to_string_lossy(sdl.SDL_GetError())),
    }
}
```

### 5.1 Mechanism

1. `c_import ns { include: "path", .. }` records a *lazy* import bound to a namespace. Nothing is
   parsed at the declaration site.
2. On the first use of a name under `ns`, the driver builds a synthetic translation unit —
   the namespace's accumulated `define` entries as `#define`, then its `include` entries as
   `#include` — and runs **libclang** over it once per (header-set, flags) pair, with the
   `flag` entries and the `pkg_config` compiler flags on the command line,
   caching the result in `.dux/cache/cimport/<hash>.bin`.
3. Cursor walk (`CXCursor_inclusion` → `FunctionDecl`, `StructDecl`, `UnionDecl`,
   `EnumDecl`, `Typedef`, `Var`, macro through `clang_getPreprocessingResult`) normalises into
   an internal `CDecl` IR: `CFun`, `CTypedef`, `CStruct`, `CUnion`, `CEnum`, `CMacro`, `CVar`.
   **Layout is read, never re-derived**: `clang_Type_getSizeOf`, `alignOf`, `offsetOf`,
   `numFields`, bitfield widths, packed-ness, enum integer type.
4. `CDecl` → Dux decls via §5.2. Names are suffixed (`type` → `type_`) only on keyword clash.
5. Unused decls are never emitted (dead-decl elimination = "don't generate it").
6. `static inline` / header-only libraries: the translation unit is also compiled with
   `clang -c -emit-llvm` into a cached bitcode archive and linked in, so `static inline`
   functions and single-implementation-header libraries (stb, cglm, cxx) are callable
   (D19). This is the difference between "painless interop" and "half the ecosystem is
   unreachable".

### 5.2 Mapping table

| C | Dux | Note |
|---|---|---|
| `int8_t`, `uint64_t` | `i8`, `u64` | exact-width types map straight through |
| `int`, `short`, `long`, `long long` | `c_int`, `c_short`, `c_long`, `c_long_long` | **distinct types** (D18): on LLP64 `c_long` ≠ `c_int`; `as` is required to cross into `i32`/`i64` |
| `unsigned` variants | `c_uint`, `c_ulong`, … | same rule |
| `size_t`, `ssize_t`, `ptrdiff_t` | `usize`, `isize`, `isize` | |
| `char` | `c_char` | signedness taken from clang's target info |
| `unsigned char` | `c_uchar` | |
| `_Bool` | `c_bool` (1 byte) | distinct from Dux `bool`, which is `i1` internally |
| `float`, `double`, `long double` | `f32`, `f64`, `c_long_double` (`x86_fp80` on x86-64) | `c_long_double` is a distinct 16-byte type, not `f128` |
| `void *` | `rawptr` | |
| `T *` (param) | `Option<*T>` | accepts `&x`, a slice's data pointer, `c"…"`, `string`, or `None` |
| `T *` (return) | `Option<*T>` | NULL means "no value" far more often than it means "crash now" |
| `const char *` (param) | `Option<*c_char>`, with implicit `string → c*` at the boundary | conversion helper `std/c.to_cstr(context, s)` for the owned case |
| `char *` (return) | `Option<*c_char>` + `std/c.to_string(Option<*c_char>) -> Option<string>` | we do not guess the length or the ownership; `to_string_lossy` for the don't-care case |
| `typedef` of an integer type (`time_t`, `off_t`) | distinct integer newtype of clang's underlying width | `c_time_t` is not `i64` even when both are 8 bytes: a 32-bit `time_t` build must not type-check like a 64-bit one |
| `struct S { … }` | `#[repr(C)] struct S` with **layout copied from clang** | bitfields, anonymous members inlined, packing all from metadata |
| `union U { … }` | `#[c_union] union U` | C overlapping members need a spelling `[OPEN-9]` |
| `enum E` | distinct integer newtype of clang's width + named constants | C enums are not type-safe; we do not pretend otherwise |
| `#define MAX 42` | `MAX: <inferred constant type>` | integer / float / string / simple arithmetic macros; the rest are skipped and listed by `dux cimports` |
| `#define f(x) …` | a generic `fn`, when the body is an expression over its parameters | arithmetic, bitwise, comparisons, `?:`, literals; a body that calls, casts, or reaches beyond its parameters is skipped and named by `dux cimports` |
| `static inline` | imported, via the cached bitcode archive (D19) | |
| `typedef void (*cb)(void *, int)` | `fn(*rawptr, c_int)` | usable with `#[no_context]` procs only |
| `extern` variables | `#[c_name("x")] global x: T` in `ns` | the Dux name is a window on the C definition; `static` variables, arrays and function-pointer-typed variables stay behind, all named by `dux cimports` |
| opaque `typedef struct S S;` | `struct S` with unknown layout, usable only behind `Option<*S>` | `sizeof` is a compile error, by design |
| `__attribute__((visibility/dllimport))` | honoured | other attributes ignored, `[OPEN-10]` |
| `#pragma pack` | honoured via clang-reported packing | |
| varargs `printf(fmt, …)` | callable directly, `c"…"` literal as format | no type checking of varargs, as in C |

### 5.3 Build flags

```dux
c_import gl {
    include: "GL/gl.h",
    link: "GL",
    flag: "-DGL_GLEXT_PROTOTYPES",
    define: "GL_VERSION_4_6" = "1",
    pkg_config: "gl",
}
```

- Both per-namespace attributes **and** `dux.mod` `[cdeps]` with pkg-config, so a project can
  declare C dependencies once and get reproducible builds.
- Include search: system defaults, `C_INCLUDE_PATH`, `-I` on the CLI, `[cdeps]` cflags.
- `-l`/`-L`/`--link-arg` pass through to the final link step.

### 5.4 Escape hatches (because real headers are hostile)

- `#[c_filter("glm_*", "glm_vec*")]` / `#[c_exclude("*_deprecated")]` so importing
  `windows.h` does not inject 10 000 decls into the namespace.
- `#[c_name("real_c_symbol")]` on a hand-written `extern "C"` decl: the 2% the importer gets
  wrong is fixed **in place**, in the same file, with no bindings file to maintain. This is the
  pressure valve that makes "no bindings" survivable.
- Hand-written path is first class:
  ```dux
  #[link(name = "m")]
  extern "C" {
      fn fma(x: c_double, y: c_double, z: c_double) -> c_double
  }
  ```
- `dux cimports <file> [--json]` dumps exactly what the importer saw, per namespace, including
  everything skipped and why.
- Hostile-header corpus in CI: `pthread.h`, `time.h`, `OpenGL/gl.h`, `SDL2/SDL.h`, a
  bitfield-heavy header, an anonymous-union header, and a generated `windows.h`-shaped monster.

---

## 6. Back end

### 6.1 Pipeline

```
dux run x.dux
  ├─ locate & read source                       (driver)
  ├─ lex → parse → AST                          (error tolerant, arena)
  ├─ resolve (names, imports, def order)        → HIR
  ├─ type check + const eval + context analysis → typed HIR
  ├─ lazy C import (libclang → CDecl → decls)
  ├─ monomorphise generics                      → instantiated bodies
  ├─ lower to LLVM IR                           (dux_codegen via inkwell, llvm23-1)
  ├─ new pass manager, -O0..-O3
  ├─ TargetMachine → .o (PIC per target)
  ├─ link: clang *.o <syslibs> (CRT/crtbegin ordering for free)   [OPEN-15]
  └─ exec + capture exit code
```

`dux check` = everything up to typed HIR (fast; the LSP's backend). v1 verbs:
`run build check test fmt cimports version lsp` (LSP ships when the front end is stable,
`dux doc`/`bench`/`repl` are not v1).

The pipeline is whole-program today, and D56 keeps it that way for as long as one module is the
cheapest answer: a build gathers every package, lowers every body, and then walks the module from
its roots and deletes the definitions nothing can reach, before the pass manager runs. The reuse
that comes after this (per-package objects, remembered front-end results) is staged in
[`docs/incremental/README.md`](docs/incremental/README.md).

### 6.2 Codegen rules

- Opaque pointers throughout, typed at the Dux level (`Context::ptr_type()`; inkwell's
  `IntType::ptr_type` is deprecated).
- **Verified against inkwell 0.11.0 / LLVM 23.1.5 on this box** (scratch spike: package →
  `default<O2>` → `.o` → `clang` link → correct stdout). Facts worth not re-learning:
  - Optimiser entry point is `Module::run_passes("default<O2>", &tm, PassBuilderOptions)`, the
    textual new-PM pipeline. The legacy `PassManager` per-pass helpers are gone in LLVM 23, so
    `-O` levels map to pipeline strings, not to Rust method calls.
  - The `TargetMachine` has to exist before passes run, and
    `tm.set_data_layout(&package)` must be called explicitly — a package's own data layout is
    empty until then, which would silently mis-layout `Option<T>`.
  - **Emit `main` as `i32 main()` returning 0.** A `void` main leaves the previous call's
    return value in `rax`: the spike's hello exited 34 (the byte count `puts` reported).
  - DWARF comes from `package.create_debug_info_builder(...)`, which takes the full CU
    description; `DWARFSourceLanguage::C99` for C-interop frames, `DWARFEmissionKind::LineTablesOnly`
    for the early milestone.
- Aggregates pass by value and LLVM legalises per the target ABI (no hand-rolled `CCState`).
- `bool` is `i1` in locals, `i8` in any C-ABI-visible signature, with truncation at the edge.
- Sum-type lowering: `{ tag, padding, payload }` struct; `match` → `switch` on the tag with a
  jump table; payloads via `gep` + `bitcast`. `Option<*T>` and spare-bits `Option<enum>` use
  the niche representation (§4.3), so `Option<*T>` is one word and `Result<*T, E>` stays
  pointer-sized when `E` fits the spare bits.
- Slices are `{ ptr, len }`; bounds checks only in debug builds.
- Context parameter: appended as the last LLVM parameter, `ptr`, non-null; `#[no_context]`
  omits it. Calls to context-carrying functions pass `context.current`.
- Mangling: `pkg$name`, generic instantiations get `$gen$<hash>`; `main` keeps the symbol
  `main`.
- Debug info: line tables + subroutine DIEs from M2 (needed to debug the compiler itself),
  full type DIEs for user types by M5, `DW_LANG_C99` for imported C types so lldb prints
  them correctly inside C frames. `[OPEN-16]` exact milestone split.
- `-emit=ir` prints textual IR (debug aid, not a build mode), `-emit=obj`, `-emit=asm`.
- What a program never reaches is deleted from the module before the pass manager runs
  (`strip.rs`, D56). The roots of that walk are `main`, the names the build asks to keep, and
  every function the data points at.
- The entry a build writes for itself, rather than reads from source, is the emitter's own
  product (D57): today that is the per-test entry `duxc test` links against the shared object.
  It is built from the test's declaration so the hidden allocator parameter is decided once, and
  it binds the root context, arms the leak report and returns 0 exactly as `main` does.

### 6.3 Targets

- v1: `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`.
- `--target=<triple>` exists from day one so the plumbing is never retrofitted;
  `x86_64-w64-mingw32` and `wasm32-wasi` (via the now-installed `lld`) are post-v1.
- Final link is delegated to `clang --target=…` whenever clang is present — correct CRT
  ordering for free `[OPEN-15]`.

---

## 7. Tooling UX

```
dux run <file|dir> [--args…]        compile + execute
dux build [-o out] [--release]      compile
dux check <dir|file>                type check only (LSP backend)
    --deps=<dir>                      another directory of packages a program may import
dux test [-v]                       run #[test] functions, exit≠0 on failure, leak report
dux fmt [paths]                     canonical formatter (formatter = AST printer)
dux cimports <file> [--json]        what did the C importer see?
dux lsp                             language server (hover, goto-def, diagnostics)
dux version | --target=<triple> | -I | -L | -l | -D | -D unused-result
```

- Manifest `dux.mod`, TOML: `[package] name, version, dux = "0.1"`, `[deps]`, `[cdeps]`.
  `[deps]` names directories of packages the way `--deps` does, resolved against the manifest's
  own home. Single-program projects need no manifest. `[OPEN-17]`
- Diagnostics are machine-parseable and stable:
  `src/app.dux:12:9: error[E0133]: non-exhaustive patterns: \`Shape::Rect { .. }\` is not covered`
  with a source snippet and caret spans (`miette` + `codespan-reporting`).
- Every diagnostic code gets a file in `docs/diagnostics/E0133.md`, which doubles as the
  language spec by example and as the negative-test index.
- LSP: `initialize`, `textDocument/didOpen|didChange`, `publishDiagnostics`, `hover`,
  `definition`. The front end already pays for this (immutable arenas, tolerant parse,
  check-only mode, no mutable global checker state).

---

## 8. Testing strategy (repo requirement)

`AGENTS.md` requires `.dux` → compile → run → stdout verified, plus unit tests per crate.

### 8.1 E2E harness (`tests/e2e/`)

```
tests/e2e/
  hello/hello.dux + hello.expected
  sum_types/sum_types.dux + sum_types.expected
  c_header_lib/c_header_lib.dux + c_header_lib.expected, with `cedge.h` beside the file that
      names it in `c_import edge { include: "cedge.h", }`
  c_imports/c_imports.dux + a `//@deps _packages` line, which says the packages under
      tests/e2e/_packages/ — `cns.doubling` and friends — are in this program
  _inputs/, a directory of program input that is nobody's program
```

- A fixture is a **directory** holding the file the directory is named for. A build gathers the
  named file's directory and everything under it, so a fixture may be more than one file and more
  than one package, and each fixture still stands on its own. Nothing that is not a program lives
  loose under `tests/e2e/`: a shared package goes under `_packages/`, an input file under
  `_inputs/`, and a directory whose name begins with `_` is never mistaken for a fixture.
- Packages are shared between fixtures through `--deps`, never by copying the Dux: a fixture that
  wants a second package writes `//@deps _packages` and imports it by name.
- Each fixture is self-contained: no network, no `$HOME` writes, no absolute paths. Scratch output
  goes to `CARGO_TARGET_TMPDIR` (`target/tmp`), never next to the fixture.
- Directive comments inside the `.dux` select expectations (implemented in
  `crates/duxc/tests/e2e.rs`):
  - `//@exit 1` — expected exit code (default 0)
  - `//@expect-error E0100` — the build must fail and stderr must contain that code
  - `//@stderr "unused"` — stderr substring for warnings that must survive
  - `//@release` — build with `--release`, i.e. through `default<O2>`
  - `//@args a b` — arguments forwarded to the program after `--`
  - `//@deps <dir>` — a directory of packages joined to the build, as `--deps` would
  stdout is compared against `<fixture>.expected`; a run fixture without one fails the gate.
- `UPDATE_EXPECTED=1 cargo test` regenerates `.expected`.
- Two permanent gates beyond the corpus: the normative `example/hello/hello.dux` must compile, run and
  print exactly `Hello, world!\n`, and no `example/*.dux` may make the compiler hang or panic
  (checked under `timeout 20`) — that test has already paid for itself once.
- **`example/*.dux` are promoted into `tests/e2e/` as milestones land**: a file moves when the
  language covers everything it demonstrates, so the review samples become the regression
  suite. Files that are not yet fully supported stay in `example/`.
- Gate: `cargo test` = unit tests + e2e, all green before any commit (`AGENTS.md`).

### 8.1a Diagnostic codes in use

| Code | Meaning | Phase |
|---|---|---|
| `E0001` | unexpected character | lexer |
| `E0002` | unterminated string | lexer |
| `E0003` | bad escape | lexer |
| `E0004` | number out of range | lexer |
| `E0005` | unexpected token | parser |
| `E0006` | unexpected end of input | parser |
| `E0007` | syntax is valid but this build cannot compile it yet — *milestone* limitation, never a language verdict | parser/codegen |
| `E0008` | statement not terminated (`;` or newline required) | parser |
| `E0009` | a `/* */` comment is missing its closing `*/` | lexer |
| `E0100` | no `main` | program shape |
| `E0101` | `main` has the wrong signature | program shape |
| `E0110` | name is not declared in this scope; also the package an import names is not in the program, or a file wrote a `std.*` package name for itself | resolver/driver |
| `E0111` | duplicate definition (top level or parameter) | resolver |
| `E0112` | call supplies the wrong number of arguments | resolver |
| `E0113` | the name belongs to another package and is written `private` there | resolver |
| `E0114` | an argument wears a name no parameter of the callee answers to | resolver/checker |
| `E0115` | a default is written where it cannot stand, or an argument with nothing to stand in for it is left out | resolver/checker |
| `E0133` | a `match` leaves a value unhandled | checker |
| `E0200` | implicit conversion would lose information; write `as` | checker |
| `E0201` | type mismatch (argument, return, operand, arms) | checker |
| `E0202` | `bool` required — condition, `!`, `&&`, `||` — but the value is not | checker |
| `E0203` | assignment to a `const` | checker |
| `E0204` | literal or constant does not fit its target integer type | checker |
| `E0205` | `#[align]` did not name one power-of-two byte count | codegen |
| `E0207` | a record value leaves one of its fields unwritten | checker |
| `E0208` | a `fn` written where a value goes waits for types nothing answers; write them where it is written | checker |
| `E0300` | a bound asks a type for a trait it does not stand behind | checker |
| `E0301` | an `impl` does not answer what its trait asks | checker |
| `E0302` | the same `impl` of a trait for a type, written twice | checker |
| `E0303` | a method name two traits in scope both answer | checker |
| `E0304` | a call cannot say what its bound asks of the type it passed | checker |
| `E0305` | a method an `impl` writes that its trait does not name | checker |
| `E0306` | an `impl` written where it owns neither the trait nor the type | checker |
| `E0307` | an `impl` says the wrong number of arguments to its trait | checker |
| `E0401` | an operator on a type that no `impl` of its trait answers | checker |
| `E0403` | an untyped literal on the right of an overloaded operator fits more than one `impl` | checker |
| `E0900` | link failure | driver |
| `E0901` | source/output I/O failure | driver |
| `E0902` | LLVM failure | codegen |

A diagnostic is written the way a compiler should talk to a person: one line saying what is wrong
(`expected `bool`, found the number 1`), a caret in the source saying what that place wanted
(`this place answers `true` or `false``), a `= note:` for the fact that explains the rule and a
`= help:` for the next thing to type. A second span is shown where the other half of the story
lives — the definition a name stepped on, the brace that was left open, the path that ran off the
end of a function — and a name written wrong is answered with the name it was reaching for.

### 8.2 Unit tests

- Lexer: token-stream snapshots. Parser: AST S-expression snapshots.
- Ty: `check(src) -> Vec<Diagnostic>` snapshots; **every negative type rule gets a test that
  asserts its diagnostic code** — that is how §4 stops being prose and becomes executable.
- Codegen: `--emit=ir` snapshots, so lowering regressions show up as a diff.
- C interop: golden `clang -ast-dump=json` output per fixture header → `CDecl` snapshot, so
  the libclang cursor walk and the `CDecl` layer are testable independently of each other.

---

## 9. Repository layout

```
dux/
  Cargo.toml                  # workspace; LLVM version pinned in [workspace.metadata.llvm]
  DESIGN.md  todo.md  ADMIN.md  history.md
  crates/
    duxc/                     # CLI binary
    dux_source/               # SourceMap, FileId, Span
    dux_lexer/
    dux_ast/
    dux_parser/
    dux_hir/                  # resolved + typed: DefId, TypeId, TypeArena
    dux_ty/                   # unification, const eval, monomorphisation
    dux_cinterop/             # libclang reader (clang-sys) + CDecl + mapping
    dux_codegen/              # HIR → LLVM IR (the ONLY inkwell/llvm-sys user)
    dux_driver/               # pipeline, cache, linking, run, lsp
    dux_diag/                 # diagnostic ids, codes, rendering
  tests/
    e2e/                      # one directory per program: <name>/<name>.dux + <name>.expected,
                              # with _packages/ for packages shared through //@deps
  std/                        # std.mem, std.io, std.fmt, std.collections, std.c, …
  example/                    # owner-facing syntax samples, one directory each (example/README.md)
  docs/
    diagnostics/              # E0133.md …
    spec/                     # 01-lexing.md …
    status.md                 # which example/ file is not yet supported, and why
```

Dependency direction is strictly downward. `dux_codegen` is the only crate allowed to know
about LLVM; `dux_cinterop` is the only crate allowed to know about clang.

---

## 10. Milestones

Each milestone ends green (`cargo test` + e2e) before the next starts.

| # | Deliverable | E2E proof |
|---|---|---|
| M0 | **Done.** Workspace, `duxc version/check/build/run`, e2e harness, `inkwell llvm23-1` linked against system LLVM 23.1.5 (**binding risk retired**: verified on this box), `hello.dux` codegen'd through libLLVM and linked | `hello.dux` → `Hello, world!` |
| M1 | **Done:** lexer, parser and AST cover the whole declared surface — declarations (`const`/`global`/`struct`/`enum`/`type`/`impl`/`namespace`/`extern`), attributes, expressions (struct values, paths, arrays, ranges, tuple members, function-pointer types) — with error-tolerant recovery. `--emit=ast` landed (`dux_ast::dump`, milestone gaps do not block the dump). `dux fmt` landed: the canonical formatter is an AST printer (`dux_ast::fmt`), round-trip- and idempotency-tested against the whole corpus; it refuses any file whose parse carried an error, so a milestone gap can never be silently rewritten away. Remaining: the resolver/checker, which M2 picks up | every `example/*.dux` parses (`every_example_parses_so_the_review_samples_stay_the_target_surface`) |
| M2 | **Done:** **resolver** (`dux_hir`): names, definition order, arity, duplicates, program shape. **checker** (`dux_hir::ty`): D25 conversion lattice, untyped literals that adopt and fold, `fn` argument/return contracts, conditions, `const` assignment — gated into `check`/`build`, contract-silent on the whole corpus. **Value `if`**: both arms parse as value blocks, the checker unifies them, codegen meets them at a phi (`else if` chains included). **Fixed arrays**: literals, repeated `[0 # N]`, zero-init annotations, index read/write, copy-on-assign, `for .. in` over arrays (`i, v`) and ranges (`a..b`, `a..=b`). **`defer`**: eager argument capture, LIFO replay at every exit; nested-block `defer` waits for the M3 runtime defer chain. **Line-table debug info**: `DISubprogram` per function, per-statement `DILocation`, `gdb` stops on Dux source lines. Remaining gaps are deliberate milestones, all since landed: tuples (`pair.0`, M5), the bounds-trap runtime (`-bounds-check`, a debug index that lands outside its view traps with its source line), and nested `defer` (M5) | `if_value.dux`, `arrays_and_loops.dux`, `defer.dux`, `bounds_trap.dux` run with stdout pinned; `hello.dux` ships `.debug_line` |
| M3 | **Done:** **records** are values — `struct` literals, nominal LLVM types (pointer equality on the info, so two `Point`s that look alike are still different types), field access, assignment that copies. **Pointers** reach machine code — `&x`, `*p`, `p.field` auto-dereferences, `p + n` is a scaled GEP, `rawptr` needs a cast before it is read or stepped. **Methods**: `impl` blocks, both receiver kinds (a value receiver copies, a pointer receiver borrows a place), the call site adds `&` when the method wants one, method symbols carry their owner so two records may share a name. **`[]T`** is `{ data, len }`: `&x` of an array is a view, `[a..b]` subslices, an array passed where a view is expected borrows its storage, `.len()` answers for both, `for v in xs` walks either. **`string`** is the same shape over bytes — literals carry their count, `+` allocates, `==` compares bytes then lengths, `for b in s` walks the bytes, `c".."` stays a bare address and `p as string` measures it. **The context**: every function that allocates — directly or through a call — carries a hidden trailing `context`, `main` creates the first one, a block that rebinds it puts the outer one back. `make`/`makes`/`free` and `defer free` go through it (four words stood where these three do until D55). **The debug allocator** maps every block flush against a guard page and heads it with a magic word, the payload size and the mapping; a location table records the `file:line` of every block, so a double free is caught and the exit report names where each unreleased block was allocated; `--release` swaps it for malloc/free with no bookkeeping at all. Remaining gaps belong to later milestones: `match`/`Option` (M4), generics and the stdlib that `List`/`mem.Arena`/`.bytes()` need (M5) | `records.dux`, `methods.dux`, `pointer_basics.dux`, `slices.dux`, `heap.dux`, `makes_and_free.dux` (written `make_and_del.dux` when this row was written), `strings.dux`, `leaks.dux`, `double_free.dux` (must trap), `guard_page.dux` (must fault), `release_allocator.dux` (must say nothing) run with stdout pinned; `structs.dux`, `pointers.dux`, `strings.dux` typecheck clean and run until a later milestone |
| M4 | **Done:** sum types whole — `enum` with payloads, `match` with bindings, guards and nesting (`Some(Some(x))`), pattern conditions (`if P := e`, `while Some(node) := walk`), `Option`/`Result` as predeclared ordinary enums, niche layout (`Option<*T>` is the pointer itself), exhaustiveness and guard-totality checking; no methods on sums — the `match` is the API | `sum_types.dux` and `option_result.dux` run with stdout pinned and stderr empty (the latter self-contained now: no `std.fs`); `optionality.dux` walks a niche-linked list; negatives: `non_exhaustive_match`, `guarded_match_is_not_total`, `arms_of_a_match_disagree`, `payload_arity_mismatch`, `variant_of_the_wrong_enum`, `hole_inside_a_variant` |
| M5 | **Done:** generics are code, not functions — a generic `fn` or `impl` is emitted once per distinct list of types a call names (`dux.max.i32`, `List<i32>.push`), `const N` travels as a value, and an instantiation nobody asked for is never emitted. `List<T>` (growing through the context) and `HashMap<K, V>` (open addressing probed by the builtin `hash`) are prelude Dux beside `Option::unwrap_or`; `std.strings` carries `less`, `starts_with`, `ends_with`, `find`, `contains`, `repeat`; `std.mem` carries `Arena` — bump allocation whose context is a Dux record whose first field is the context itself, so `context = arena.ctx()` redirects every later allocation, memory the arena cannot serve falls through to the context behind it, and one `destroy` takes the block back. **The context now dispatches through its own slots**: allocation and free read the two function words of whatever context is current, which is what a rebindable name needed to become real. A `fn` value (`cb := &doubling`, `cb(21)`) is one word and an indirect call, `&` takes the address of a `#[no_context]` function, and untyped arithmetic adopts the type a call asks for (`take(4 * 1024)`). `defer` reaches every block that exits on its own — plain blocks, branch arms, loop bodies, `match` arms: a block fires what it captured on the way out, a `return` replays the whole chain along its path, and a `break` or `continue` replays what stands armed on its own way out. `.runes()` decodes UTF-8 into a `[]rune` the context owns: a sequence with missing continuations writes U+FFFD and steps one byte, and a stray continuation byte steps silently. `free(NULL)` is a silent no-op in both allocators — the debug one lets the null go before the magic check, the release one hands it to libc — pinned by `free_null.dux` | `generics.dux`, `memory.dux`, `list.dux`, `hashmap.dux`, `hash_keys.dux`, `strings_lib.dux`, `arena.dux`, `runes.dux`, `defer_nested.dux`, `free_null.dux` run with stdout pinned |
| M6 | **Done:** `#[c_include("head.h")] namespace name;` (written `mod name;` until D53 renamed it) reads a real header through libclang and fills the namespace — functions, structs, unions, enums (with their real representation types), `typedef` chains that resolve to exact widths, pointers that arrive as `Option<*T>` through the null niche, `va_arg` builtins named with their va_list tag, opaque records that promise only their name. `#[c_link]`, `#[c_pkgconfig]` (`--cflags` in, `--libs` out) and `#[c_flag]` reach the link line; `#[c_name]` fixes a symbol name in place. The named header is compiled by clang into the program's own bitcode, so `static inline` definitions and header-only libraries cross by including them twice: once by the importer, once by the header itself, the wrapper calling the parenthesized name so a macro of the same spelling cannot interfere. `duxc cimports` says what crossed and names every skipped declaration with a reason — hostile headers (`pthread.h`, `SDL2`, `GL`, `sqlite3`) report rather than die. The C integer ladder (D18) is its own rung: `c_long` and `i64` are the same width and different types. **`long double` crosses as `c_long_double`** — the machine's widest C float, `x86_fp80` on x86-64 — sitting in records, passing by value exactly as clang passes it, widened from an IEEE float for free and narrowed only by a written `as`. Expression-shaped function-like macros cross as generic functions — the arithmetic, comparisons and `?:` the body is made of, with the macro's own literals. **Global variables cross as windows on the C storage** — `#[c_name("x")] global x: T`, read and written in place through the namespace that carries them; `static` variables belong to their translation unit and say so. Remaining: macro bodies beyond an expression, array and function-pointer globals, variables of opaque record type — all reported, none silent | `c_interop.dux` runs against `stdio.h`, `string.h`, `time.h` and a header-only library, stdout pinned; `c_header_lib.dux`, `c_stb.dux` (decodes a real PNG through the compiled header), `c_imports.dux`, `c_name.dux`; hostile headers parsed in CI |
| M7 | **Done:** the `-O2` pipeline runs the whole corpus in the release build, and every fixture that does not live in the debug runtime prints exactly what the debug build pinned — guard pages, poison, bounds traps and leak reports are the debug build's own speech (`//@debug_only` says so). **The debug info describes the program**: every function carries its real signature — records with fields and byte offsets, sum types as tag beside variant payloads, arrays, slices, pointers — every binding, parameter and loop variable announces itself, and imported C records answer by their C names, so `lldb` prints `(Point) p = { x = 3, y = 4 }` out of the running program (`debug_types.dux` pins the DWARF with `llvm-dwarfdump`). and an `lldb -batch` smoke test stops the running program and reads its variables. **`dux test` runs each `#[test]` function alone** — one executable, one process, so a trap takes only its own test down — and the debug runtime's leak report is part of the verdict: a test that finishes holding memory failed. `assert_always(cond)` stops the program where the condition says no, in every build; `assert` says the same until `-O2` decides otherwise. | release stdout identical across the corpus, pinned by `the_release_build_prints_what_the_debug_build_pinned_across_the_corpus`; `hello_optimised.dux`, `fizzbuzz.dux`, `release_allocator.dux` run at `-O2` with stdout pinned; pointers and allocations answer for themselves — `free_a_number`, `free_two_owners`, `new_a_value`, `make_no_length`, `make_counting_words`, `del_a_number` |
| M8 | **Done:** **`dux.mod`** — a program can be more than the directory it lives in: `[package] name`, `[deps]` directories join the package roots, `[cdeps]` packages feed their `--cflags` to every C translation unit and their `--libs` to the link, and a vouched-for package that is not there is a compile-time error, not a link-time mystery. pkg-config lends its libraries whole (`-L` paths and all), and `#[c_pkgconfig]` speaks the same at the namespace. **`--target=<triple>`** builds for another machine: the target machine's data layout and object format, the C translation units compiled for the triple too, and the link driven through clang with `--target` — a Windows `.exe` built on a Linux box, PE32+ and all; the debug runtime stays home, so a cross build goes `--release`. **`duxc lsp`** serves an editor over stdio: diagnostics are the compiler's own, published per document as the buffer changes; hover says what a name is (`fn greet(name: string) -> string`, `greeting := …`); go-to-definition lands on the name as it was written — into the package file that declares it when that is not the file being read | `a_manifest_grows_the_package_roots_and_vouches_for_its_cdeps` runs a `[deps]`-vendored, `[cdeps]`-zlib project end to end, `a_manifest_that_vouches_for_a_missing_package_says_so`; `a_cross_built_hello_is_a_windows_executable` builds and links a real PE32+; `tests/lsp.rs` drives a live `duxc lsp` through initialize/didOpen/didChange/hover/definition and reads the framed JSON-RPC back |
| M9 | **Done:** **packages replace paths.** A file writes the package it belongs to (`package game.render`; the dots are cosmetic, `game.render` is one package) and a build gathers the entry file's directory plus every `--deps` root and the manifest's `[deps]`, so `import std.strings` names a package the build already read rather than a file it goes to fetch. `std` is reserved for the library written into the compiler (D33). `pub` is gone: **a name is open unless it says `private`**, and `private` marks a declaration written at the top of a file — a method or a field is written bare, and the package it lives in is what keeps it. `mod` is gone with it — the C declarations a header answers are kept under a `namespace`, which is a name, a `;` and the `#[c_include]`/`#[c_link]`/`#[c_pkgconfig]` attributes above it, and a `namespace` that promises no header is refused. Visibility, imports and the driver's whole file-loading story got smaller: there is no package search, no path resolution and no import cycle to detect, because a program's packages are simply the files it was gathered from | `import std.strings` and friends across the whole corpus; `a_package_name_and_its_dots_are_recorded`, `a_quoted_import_is_refused_and_says_what_to_write_instead`, `a_program_may_not_write_a_std_package_name`, `a_declaration_is_open_until_it_says_private`, `a_private_name_shows_where_it_lives`, `a_lone_pub_says_the_language_changed_its_mind`, `a_namespace_is_a_name_and_its_attributes_and_nothing_else`, `the_word_mod_says_how_a_namespace_is_written_now`, `a_package_names_itself`, `a_binding_stays_in_the_file_that_wrote_it`, `a_package_word_a_file_never_wrote_is_refused`, `the_standard_library_under_another_word`; every fixture and example is a directory holding the file it is named for, and fixtures that want a second package get one with `//@deps _packages` rather than a copy of the code |
| M10 | **Planned (D56):** the build stops repeating itself. **Phase 0:** what a program never reaches is never built, `duxc test` makes one program instead of one per test, and the files are parsed on more than one thread. **Phase 1:** a package's interface (its exported signatures, record layouts, trait implementations and own diagnostics) is written out with its fingerprint, and an unchanged package is neither re-checked nor re-reported. **Phase 2:** one LLVM module and one object file per package, with `linkonce_odr`/COMDAT linkage for the monomorph instances and the type metadata two packages may both produce, and one owner for each `global` and each runtime helper. **Phase 3:** a package is rebuilt when the key of its own text, its imports, and every flag that reaches machine code changes | a one-line change to a 150-package program rebuilds in a fraction of the clean build; `duxc test` over N tests pays one lowering; an unchanged program says its diagnostics twice in the same order; two packages instantiating one type link |

Not scheduled: async, SIMD, reflection, C++, comptime interpreter, self-hosting, package
registry, hot reload.

---

## 11. Risks

1. **C interop is the moat and the trap.** Zig spends a large share of its codebase on clang
   AST compatibility. Mitigations: the internal `CDecl` layer, layout read from clang metadata
   only, `#[c_name]` in-place override, `dux cimports`, and the hostile-header corpus (§5.4).
2. **Bleeding-edge LLVM bindings.** `inkwell 0.11.0` + `llvm23-1` matches system LLVM 23.1.5
   today **and has been measured on this box** (package → `default<O2>` → `.o` → `clang` →
   correct stdout); a Fedora LLVM bump is still the risk. Mitigation: LLVM version pinned
   in workspace metadata, `llvm-sys 231` pinned, `ADMIN.md` records the pairing, and
   `dux_codegen` stays the only crate that touches LLVM so a bump is one crate's diff.
3. **Context parameter vs C ABI.** Resolved by `#[no_context]` (D10) + a checker rule that
   allocation in a `#[no_context]` fn is an error; M6 has an e2e test that passes a Dux
   callback into C.
4. **Generics without traits ⇒ opaque errors at instantiation sites.** Mitigated by
   "in instantiation of …" notes and the diagnostics corpus.
5. **Scope creep from Zig/Odin envy** (comptime, `@embed`, inline asm, allocator interfaces,
   `unsafe`). Each is a §1.1 non-goal until it has a written spec and a decision.
6. **Syntax churn after M1.** `example/` is the single review surface precisely so this dies
   now rather than at M4.

---

## 12. Decision log

| ID | Decision | Status |
|---|---|---|
| D1 | Host implementation language: Rust | decided 2026-11-23 |
| D2 | LLVM 23 (system 23.1.5), version pinned in workspace metadata | decided |
| D3 | **Link libLLVM via `inkwell` (feature `llvm23-1` / `llvm-sys 231`)**; textual IR is a debug output only | decided |
| D4 | C interop: lazy `#[c_include] namespace ns;` (written `mod ns;` until D53) + **libclang** reader; never binding files | decided |
| D5 | No borrow checker, no GC, no runtime, no async | decided |
| D6 | Layout of C types is read from clang, never re-derived | decided |
| D7 | `Option`/`Result` are predeclared ordinary enums in universe scope | decided |
| D8 | Rust-shaped sum types: **one `enum` keyword** with payloads; `match`; payload-less integer-backed `enum` deferred | decided (deferred part `[OPEN-4]`) |
| D9 | **Single return value**; multiple results via tuple | decided |
| D10 | **Odin-style implicit `context`** with hidden parameter; `#[no_context]` opt-out for C callbacks | decided |
| D11 | **No error sugar in v1.** `Result<T, E>` + `match`/`return`. `?` / `or else` are additive later | decided |
| D12 | Errors parameterised per function; no global error set | decided |
| D13 | `List<T>`/`String`/`HashMap<K, V>` are stdlib types (not built-in syntax); `[]T` slice is the only built-in container type | decided |
| D14 | `panic` = print + trap, no unwinding, defers do not run | decided (confirmed) |
| D15 | **No metaprogramming**: constant folding, `when`, `const` generic params only | decided (confirmed) |
| D16 | `*T` is never null; `Option<*T>` is the only nullable pointer ⇒ niche optimisation is mandatory from M4 | decided |
| D17 | Implicit numeric conversion iff lossless; always explicit for `c_*`/newtypes; `int` = `i32`; trap-in-debug / wrap-in-release overflow | decided |
| D18 | Distinct `c_int`/`c_long`/`c_char`/`c_long_double`/`c_bool` types kept; Dux code uses Rust-family types and converts with `as` | decided |
| D19 | `static inline` and header-only libraries supported by compiling the TU to a cached bitcode archive | decided |
| D20 | C enums import as distinct integer newtype + named constants (Dux `enum` backing deferred) | decided |
| D21 | Domain: games / game engines. Stdlib and interop test corpus follow that | decided |
| D22 | Generics are monomorphisation-only, no constraints | decided |
| D23 | LSP is a stated goal; front end is arena/immutable/error-tolerant to serve it | decided |
| D24 | No `unsafe` keyword | decided |
| D25 | E2E harness with `.expected` files gate every commit; `example/*.dux` graduate into it | decided |
| D26 | Declaration forms `x := e` / `x: T = e` / `x: T`, plain `=` assigns, **no `let`, no `mut`**; `const` + `global` at package scope | decided (owner, round 2) |
| D27 | Pattern conditions `if P := e` / `for P := e` instead of `if let` / `while let` | decided (owner, round 2; the loop renamed by D37) |
| D28 | Statements end at a newline, `;` or `}` — no semicolon required, none forbidden; `;` is mandatory only between clauses on one line. The lexer flags "newline preceded this token", the parser applies it at statement boundaries | decided (implemented in M0) |
| D29 | `println(s)` lowers to `puts(s)`, `print(s)` to `fputs(s, stdout)` — the compiler never appends a newline to a literal it is already emitting | decided (M0) |
| D30 | **Bitwise operators** `& \| ^ << >> ~` and their compound forms, on whole numbers only. They bind **tighter than the comparisons** (Rust's ladder, not C's), so `flags & MASK != 0` asks about a bit. A shift keeps the type of the value it steps and reads the other side only as a count; a count that reaches the width is a step off the end of the value — the debug build stops where it happened, the release build steps by the low bits of the count. An untyped constant shifts mathematically and still has to fit what it is poured into. `~` turns a whole number over; `bool` keeps `!` | decided (xudlib prerequisite L-1) |
| D31 | **`const` and `global` arrays.** A fixed array is a value type, so it needs no special case at file scope: `const WORDS: [u32, 3] = [1, 2, 3]` is one object in read-only storage — the compiler finishes the literal, folds each element into its declared element type and refuses one that does not fit or one that overflows the length — and `&WORDS` is the same slice coercion a local array has, which is how a generated table reaches a C call. A `global` array is the same shape with storage the program may write. A `const` array lives in the binary rather than in a register, which is what a table of thousands of words costs nothing to start | decided (xudlib prerequisite L-5) |
| D32 | **`std.strings` cuts text up, and reads numbers back.** `split` and `split_lines` answer `List<string>` whose parts are **views** of the text they were cut from — no part is copied, so the caller `destroy`s the `List` and owes nothing for the parts. `parse_int`, `parse_i64` and `parse_usize` answer `Option<T>` where C's `atoi` answers `0` and cannot be told apart from the text `"0"`: blanks, an optional sign, at least one digit, blanks, the end — anything else is `None`. Digits past what the type holds are walked rather than wrapped and give `None`, which is also how `-9223372036854775808` is read exactly: the digits are kept negated, so the run never leaves the type | decided |
| D33 | **The standard library travels inside the compiler.** A build script walks `std/` and writes the text of every package into `duxc`, so `import std.strings` is answered by the binary that reads it: no environment variable is needed to name a standard library, and a compiler and its `std` cannot be out step with one another. Order of looking: the root `$DUX_STDLIB` names, because whoever set it means it; the `std` in the binary; then the package roots on disk, nearest first — and a `std` package name a program writes for itself is refused outright, so a directory beside a program cannot quietly stand in for the standard library | decided |
| D34 | **Bytes and text cross with a written `as`.** `[]u8` and `string` are the same two-word view over a span of bytes, so the cast — in both directions — rebuilds the view from its own data and count: no copy, no `strlen`. That is what lets `fs.read` hand back the byte count `fread` reported rather than the bytes up to the first NUL, and a `strings.Buffer` answer its storage as text. It stays a **written** `as`: no implicit coercion, and the element must be `u8`, because that is the only element whose bytes are the text's bytes — `[]u32 as string` remains refused | decided |
| D35 | **The standard library's rules are stated once.** A result is either a **view** — borrowed, allocated by nothing, never `free`'d — or **owned**, and the function's comment says which in its first word. Every collection belongs to the caller; a function that would only append takes `into: *List<T>` and returns nothing. A function that allocates nothing is `#[no_context]`, which is what gives it an address, and the address is what a comparator or predicate is passed as — so an algorithm comes in whichever of two shapes fits: **operator-driven** (`min<T>`, `sort_ascending<T>`), reading `<` and `==` straight, or **callback-driven** (`find_if<T>`, `sort<T>`), taking a named `#[no_context]` function, which is the shape text and records use. Failure is a value — `Option` where the answer may be missing, `bool` for a question, `panic` only through `unwrap`/`expect`/`assert`. Byte classes are ASCII and total; rune walks decode in place and allocate nothing. Sorts are stable; searches state their precondition in one line | decided |
| D36 | **`duxc run` gives the program its stdin, and the harness names the surroundings.** The child inherits the parent's stdin, so `duxc run solution.dux --release < input.txt` works — which is how a program that reads its input from a pipe is compiled, run and tested by the compiler driver at all. The e2e fixtures gained `//@stdin <file>` and `//@cwd <dir>` (both resolved under `tests/e2e/`), and the release road honours them the way it honours `//@args`, so "the file, as lines" and "all of stdin" are pinned behaviour, not aspirational ones | decided |
| D37 | **`for` is the only loop keyword that tests anything.** A loop over a condition is `for cond { }` — the head is a `bool`, or a pattern that binds (`for Some(node) := cursor { }`) — and `while` is gone. One keyword now owns the whole family, read the same way each time: what is written before the `{` is what the loop runs on, whether that is a condition (`for full(bag)`), a counter (`for i := 0, i < 3, i += 1`), or what the collection gives up (`for v in xs`); `for { }` tests nothing and runs until its body says stop. `while` stays **reserved** so an old program is refused by name — *there is no `while`: a loop over a condition is written `for cond { }`* — rather than read as an identifier it has never seen | decided (owner) |
| D38 | **A definition carries its body, and a blank one says do nothing.** A `fn` written in Dux — at the top level or in an `impl` — is written with a block; `{ }` compiles to a function that does nothing and comes back, so every call reaches a symbol of its own. A body that runs out under a declared result is still refused — *not all paths return a value from `value`* — because doing nothing cannot hand over a number. A trait reads the same line: `{ }` is a default that does nothing, no block at all is the requirement every `impl` answers. A function that lives outside Dux is **declared** without a body, and only inside an `extern "C" { }` block: `fn quiet();` is refused outside one, and a body written inside one is refused too, because the block has just said the body is somebody else's. (This row once refused a blank body outright, `E0206`; the owner reopened it and the blank body is a nop now. `E0206` is retired and its number stays unspent.) | decided (owner) |
| D40 | **An operator reaches its trait on a type of the program's own.** The lattice answers first — D30 is untouched: numbers, text and pointers keep the operators they always had, checked and lowered by the compiler — and a `struct` or `enum` that asks an operator asks its trait: `+ - * / %` of `Add<Rhs, Out>`…`Rem`, `== !=` of `Eq` and the ordering ladder of `Ord.less`, `& | ^ << >>` of `BitAnd`…`Shr` with `~` of `Not`, unary `-` of `Neg`. The traits are **loose**: the right-hand type and the result are parameters, so one type answers one operator several ways — `Mul<f32, Vec3>` scales a vector and `Mul<Vec3, f32>` measures it — and the `impl` is chosen per call by (Self, Rhs). Coherence gives one `impl` per (trait, Self, arguments), so no call is ambiguous; an untyped literal pours into a numeric `Rhs` and *more than one answer here* (`E0403`) refuses the call when two `impl`s could give it, *no `impl` answers it* (`E0401`) when none does. `impl Eq` is how a type says what equal means — there is no structural comparison behind it. Compound forms (`+=` … `>>=`) step through the same door; there are no user-defined operators and no operator `impl` for a built-in. (D39, the traits decision itself, is still the owner's to log; the machinery this decision rides on is built.) | decided (owner) |
| D41 | **A comment is written two ways, and the formatter keeps both.** `//` runs to the end of its line; `/* */` runs over as many lines as it takes and **holds another `/* */` inside it**, so a block of code may be commented out without editing the comments it already contains. A comment is never a string and a string is never a comment: a quote inside a comment is comment, a slash inside a string is text. A `/*` whose `*/` never arrives is `E0009`, said once at the `/*` that opened it, with the rest of the file read as comment so everything before the mistake is still checked. A newline written inside a `/* */` is still the newline the reader pressed: it ends the statement it sits in, exactly as one written outside a comment does. Neither spelling is discarded — the formatter re-emits every comment, and a `/* */` keeps its lines: the block moves to the indentation of the code around it and the lines beneath it keep the place they had beside the `/*` | decided (owner) |
| D42 | **A `match` owes every value its subject can hold, and a pattern reaches only as far as it is written.** Naming a variant reaches it whole. Testing a value inside what the variant carries — `Status::Warn(1)`, `Flag(true)`, `Rect { w: 1.0, .. }` — reaches part of it, so the rest is owed (`E0133`), and the hole is spelled as the arm that would close it: `Status::Warn(_)`, `Status::Fail(false)`, `Shape::Rect { .. }`, `Option::Some(None)`. A `bool` a variant carries is enumerated like a sum of two values, so `Flag(true)` alone owes `Flag(false)`. What the checker does not walk is the combination of values a variant that carries more than one thing can hold: an arm that tests two of them at once, or arms that test different ones, is taken to reach the whole variant — saying more than it checked would be a lie | decided |
| D43 | **A `for .. in` walks a value that hands out its items one at a time.** A range, an array, a slice and a string are made of places and are walked as they always were. Anything else is walked by asking it: the loop holds the value in a place of its own and asks it for the next item until the answer comes back `None`, binding the loop variable to whatever each `Some` carried. So a walk is any value with a `next` that answers `Option<T>` and takes `self` **by pointer** — one that took `self` by value would be handed a fresh copy every round and never get past the first item, which is a loop that never ends, and the checker refuses to compile it. `for i, v in walk` is refused too: a walk has no places to count. What the loop turns into is the loop and the `match` a program would write by hand, so `break`, `continue` and `defer` keep the rules they already had. `List.iter()` is the standard library's walk; it holds a view of the filled prefix, so a `List` grown or destroyed mid-walk leaves the walk holding memory that is no longer the list's — the standing rule for views, not a new hole | decided |
| D44 | **A whole number says which base it is written in.** Decimal keeps no prefix; `0x`/`0X` writes hexadecimal and `0b`/`0B` writes binary, so `0b11011` and `27` are two spellings of one value, and `_` may be written between any two digits to space them out (`0b1010_0101`, `0xff_00`, `1_024`). The base is only how the digits are written: what the checker sees is the number, which stays untyped and pours into any integer type that holds it (D17), and a number that reaches past `u128` is refused whichever base it was written in. A digit the named base cannot hold — the `2` of `0b102` — is refused where it is written, with the part that is not the number named: the compiler does not read `0b102` as `0b1` and leave the `2` to be someone else's problem | decided |
| D46 | **An argument may be written with the name of the parameter it stands for.** `pow(base=5, exponent=2)` says out loud which value is which, which is worth the syntax whenever two parameters share a type. The name is checked where the callee is known — a function, a method (whose receiver was written before the dot and is never named), a generic, a trait method, a C declaration — and a name that no parameter answers to, or one standing where another parameter was written, is refused where it is written. Nothing else changes about a call: the arguments keep the order the parameters were written, because that is the order their values are computed in, and a name is a check on that order rather than a way of shuffling it. Names are optional, and any argument may wear one beside arguments that wear none. Three things are refused rather than guessed at: a call through a value (a function pointer carries no parameter names), a built-in word, and a variant constructor (a payload is a type, and a payload written with fields is written with braces). Nothing is offered for skipping a parameter by name: a name stands where its parameter was written, and D47 lets a call leave out only the last arguments | decided |
| D45 | **A text may be written over several lines.** `"""…"""` holds a `string` across as many lines as it takes, and `$"""…"""` does the same with holes in it (three quotes, until D54 replaced them with `#` marks and kept everything this row says about them). What is written between the marks *is* the text: no escape is read (`\n` is a backslash and an `n`), a quote that comes one or two at a time is text, indentation is text, and the only thing that closes the text is three quotes in a row. A newline inside the marks is therefore text and not the end of the statement, which is what makes the spelling legible at all: one call may hold a whole banner, template, or expected output. The plain `"…"` keeps escaping and keeps ending at the first quote on its line, so a hole in `$"…"` still cannot hold a string literal — between marks it can, because nothing there ends the text early. Two things are deliberately not offered: no way to end the text with a quote written flush against the closing marks (a space, or a concatenation, says it), and no triple single quotes, which would be a second spelling of the first with nothing to answer for | decided, spelling replaced by D54 |
| D47 | **A parameter may be written with what it stands for.** `fn log(message: string, times: i64 = 1)` answers `log("hi")`, `log("hi", 2)` and `log("hi", 2, true)`. A default is written where the function was written, so what stands in it names a constant, a global or a call — never a parameter of the same function, which no call has supplied yet. Defaults go last in the parameter list, because a call leaves out the *end* of its argument list and nothing else; a parameter written without a default after one written with a default is refused where it is written. What a default holds is made again for every call, at the place the call stands, so nothing written there is shared between two calls, and a name inside it is read as the function wrote it rather than as the caller happens to name things. A default needs a body to stand in for: a trait's method declaration, an `impl` of a trait, and a C declaration take none, because there it is the interface rather than the body that says what a call owes; a function written with type parameters takes none either. A call that leaves out an argument with nothing to stand in for it is told which one it owes, by name and type | decided |

| D48 | **A chain may be written through an `Option`.** `found().?name` walks whatever follows `.?` only when the `Option` holds something: where it holds nothing the chain holds nothing, and nothing past the mark is reached. A chain answers with an `Option` of whatever its last step reached — and when that is itself an `Option`, with that one rather than a box around it, which is what lets `.?` be written again in the same expression. Nothing walks out of the enclosing function, which is the whole difference from `?`: a chain is worth writing where nothing returns an `Option`, `main` included. What follows the mark is read exactly as the same steps written plainly are, so a field that is not there is said where it was written. `.?` needs an `Option` to reach through — a `Result` hands its failure back with `?`, and nothing else holds a value to reach for. A chain answers with a value rather than a place, so nothing is written *through* it; a statement boundary ends a chain, and a mark with nothing after it is refused where it stands | decided |
| D49 | **What an `Option` does not hold may be stood in for.** `found() ?? 0` answers with what the `Option` holds, or with what was written after the mark when it holds nothing. The stand-in is read only on the path that needs it, which is what makes it worth writing where standing in does work — making a value, calling something that prints or allocates — rather than paying for a value that is thrown away. A stand-in written as an `Option` keeps the answer an `Option`, which is what lets `first() ?? second() ?? 0` be written as one row: each mark stands in for the one before it, and the last answers with a value. Only an `Option` is stood in for. A `Result` failure is not nothing, it carries a reason, so `tried() ?? 0` is refused where it is written and told to `match` the failure or hand it back with `?` — a language that warns when a `Result` is dropped silently would contradict itself otherwise. `??` sits below every other operator, so each side reads as a whole expression, and a statement boundary ends the row: what comes on the next line is a new statement, not more standing in | decided |
| D50 | **`?` walks a failure out, and nothing more.** The mark takes what stands behind it — the payload of a `Result`, the value of an `Option` — and hands the failure out of the enclosing function unchanged: the same failure type, or one a written `impl From` teaches it to become. It is written wherever a failure is worth handing back: in a binding, as a statement of its own, inside a loop, inside a nested block, inside a hole of an interpolated text. A `defer` written in that function runs on the way the mark walks out, as it does on every other way out. Two crossings are refused rather than guessed at. An `Option` walked out by `?` from a function that owes a failure has no reason to hand back, and an error saying nothing is worse than no error; a `Result` walked out by `?` into a function answering with an `Option` would have to drop the reason it carries, which is the one thing this language warns about elsewhere. Both are said where they are written, with the way out named — `??` (D49) or a written `match` for the first, a `match` or a `Result` answer for the second | decided |
| D51 | **A `fn` may be written where a value goes.** `map(xs, into, fn (n: i32) -> i32 { return n + 1 })` is a declaration's shape without the name, and the value it makes is exactly what `&named_function` makes: the address of a function, one word, the shape every `fn(A) -> B` slot — and C — already receives. What was written anonymously is settled at compile time into a function of the scope that wrote it, so nothing about the value is hidden at run time: it is a function that simply has not been named. A closure reads its own parameters and every name the file declares — a `global`, a `const`, a named function, another closure — and it never carries the hidden allocator, so building anything is the job of the function it was written in, not of the callback. A body that reads a name of the function writing it — a local, a parameter, the receiver, a variable of the loop it stands in — is refused where it is written, with the name and the way out said: pass it as a parameter. Capturing is not a parser gap but a different value — an address *and* an environment, no longer one word, no longer what a bare `fn` slot or a C callback can hold — so it waits for the closure type that would carry it (`[OPEN-7]`); refusing it is what keeps every closure a function | decided |
| D52 | **A `fn` written where a value goes need not write its types.** The place a value lands in already knows what it receives: a `fn` slot says what the parameters hold and what the `fn` answers, and a closure written there reads both off it. A closure bound to a name with no slot in sight takes its parameters from the calls that hand it values and its answer from what its `return`s answer, one answer joined from all of them; a closure written inside another is read the moment the outer body first needs what it answers, so a chain of them settles in the order the chain leans. What one place has answered a second may not answer differently: two calls handing one closure different types, or a body refusing the answer its slot asked for, are said at the second place, not quietly kept. What nothing answers — a parameter no call ever hands a value — is refused where the closure is written (`E0208`), with the way out being to write the type there; a recursive closure is that case, and its answer is one written type. Settled types are written back into the program as if the programmer had written them, so a closure is read downstream exactly like a declaration and codegen knows no word for inferred | decided |
| D53 | **A package is a name a file writes for itself, and a name is open unless it says `private`.** An import names a package — `import std.strings`, or `import std.strings as text` to bind another word — and never a path: an import written as a quoted path is refused, with the new spelling in its help. A build **gathers** its packages instead of loading them: it reads the entry file's directory and everything beneath it, plus every `--deps` root and the manifest's `[deps]`, and the `package` headers of those files are the whole set of names an import may reach. What that deletes is the part of a compiler that goes looking: no package search, no path resolution, no import graph, no cycle to detect — an import is a statement about visibility, made against programs already in hand. Where a binding lives was settled with it: **an import binds its word in the file that wrote it and nowhere else**, and **a package may always name itself**. So a program is one namespace per package — every package arrives as a namespace under its own word, and the word an import wrote for it never renames it, which is what lets one package be reached under two words by two files that want two words — while the names written through those words are settled to the package they belong to before the program is typed. A file that says a package word it never wrote is answered where it wrote it (`E0110`, with the import to write named in its help), and two packages whose names end alike, and so want one word, are refused. Four rules keep the model honest. The **dots are for the reader**: `package game.render` is one package called `game.render`, not a `game` holding a `render`, because a hierarchy would be a second namespace nobody asked for. Two roots holding one package name hold **one** package written in two files, so vendoring cannot silently shadow. A root given by `--deps` may never contribute the entry point: `fn main` belongs to the program being built. **`std` is reserved** — a file outside the standard library that writes `package std` or `package std.anything` is refused, because an import of `std.io` must answer one thing. Visibility is the same decision seen from the other side: `pub` is deleted rather than inverted, so the common declaration says nothing and `private` is the exception that keeps a name inside its package. It marks what stands at the top of a file — `fn`, `struct`, `enum`, `trait`, `const`, `global`, `type`, `namespace`, `extern` — and nothing else: a method, a field and a variant are written bare, and no spelling is invented for keeping one of those back. The last thing `mod` was — the name a C header's declarations answer to — becomes `namespace`, which is a name, a `;` and the `#[c_include]`/`#[c_link]`/`#[c_pkgconfig]` attributes above it, and one that promises no header is refused because that is what distinguishes it from a package; the inline `mod x { }` body is gone with no replacement, because that is what a package file is for. Both old words stay legible: a lone `pub` or `mod` is answered with what to write now. A package the program never imports is still read and syntax-checked (its diagnostics are held back until it is imported, unless it was gathered with the entry), so a broken file in a vendored root is said when it is reached for rather than on every build | decided (owner) |
| D54 | **A text that runs over lines, or holds a quote, wears `#` marks.** `"""…"""` and `$"""…"""` (D45) are deleted: `r"…"` already ran over lines and read no escape, so the one thing three quotes answered for was a quote written inside the text — and a delimiter with no way to escape it is a thin answer indeed. What answers for it now is the count of `#` written between the prefix and the quotes — `r#"…"#`, `r##"…"##`, `$#"…"#`, `c#"…"#` — which closes only at a quote followed by that same count. What is written between the marks *is* the text: no escape is read, a quote is text, indentation is text, and a newline inside the marks is text rather than the end of the statement, so one call still holds a whole banner, template or expected output. `$#"…"#` is the interpolation that runs over lines and lets a hole hold a string of its own, which is the other thing three quotes were for. Three rules keep the set honest. **`r"…"` stays raw**: it ends at the first quote written to it and reads no `\"`, because a raw text that read `\"` could not hold a text ending in a backslash — `C:\dir\` — and would not be raw; a text that wants quotes of its own wears marks. **One set of escapes**: `"…"`, `c"…"`, `$"…"` and `'…'` read the same escapes and refuse the same ones (`\n`, `\t`, `\r`, `\0`, `\\`, `\"`, `\'`, `\$`), where `$"…"` had been copying its text out of the source verbatim, so `$"a\nb"` printed a backslash and `\q` said nothing; a brace written for itself is doubled, and `\{` — which used to open a hole — is answered with the doubling. **The marks a program wrote are the marks it gets back**: a raw text and an interpolation carry their count, so the formatter gives `r##"…"##` back as it was written and raises the count only where the text held would otherwise close the text early. A program that still writes `"""` is answered where it wrote it (`E0005`, with the marks to wear named in its help), and the text between the three quotes is read as the raw text it meant, so everything written after the mistake is still checked. No `b"…"` text is offered beside these: bytes are `[]u8`, `.bytes()` reads them out of a `string` and a written `as` moves between the two (D34) | decided |
| D55 | **Two words build memory and one gives it back.** `make(T)` answers with a pointer to one zeroed cell, `makes(T, n)` with a view over `n` zeroed elements, and `free(owner)` takes back the single owner it is handed: the pointer `make` answered with, the run `makes` answered with, or the text an operation built. Four words said these three things before — `new` and `make` differed only in how many, `free` and `del` only in which shape the answer wore — so every caller carried two pairings that say nothing, and a view released by the wrong word was a compiler message rather than a mistake. The type stands in the first argument of both builders and nowhere else, which is the one argument read as a type rather than a value; a program that declares its own `make`, `makes` or `free` is heard as itself, as it always was. `free` asks its one argument whether it holds an owner — a pointer, a view, text, or a type the checker could not work out across a module boundary — and refuses a number, a bool or a record where it was written, because memory that was never built cannot be given back; two owners written in one call are refused too, since the second is a separate act with its own mistake to make. Both builders zero what they reserved: a run nobody wrote is read as data by whoever takes the view, and a cell nobody wrote is read through a pointer the program never wrote. `new` and `del` are ordinary names now, not reserved words, so a program that binds one for its own work is heard as itself; a program that only calls one is answered where it stands, with the word that replaces it named in its help. Nothing is freed by a destructor and nothing is freed on the way out of a scope: `defer free(x)` remains the idiom (D10, D35) | decided |
| D56 | **The build reuses what did not change.** Incremental compilation leaves the non-goals (§1.1). The language settled the question already: a package is a name a file writes (D53), its imports are names, and what it hands the packages that import it is the signatures it exports, so splitting the work across builds changes what the compiler repeats and not what a program means. Four rules keep the reuse honest. **What a program never reaches is never built**: the lowering writes bodies, a walk over the module from `main`, the globals and the names the link needs by name deletes the definitions nothing reaches, and that walk follows the references the lowering really wrote, so nothing a program uses is ever dropped. **One run of the tests is one program**: every `#[test]` function stays in it and an argument says which one runs, because paying for the whole program per test made the tests the dearest part of the language. **A package is rebuilt when its own text changes, or the interface of a package it imports changes**, and what an unchanged package said is said again exactly as it was said, because the corpus pins the words of a program and a cache that reorders a warning is a broken cache. **The key of a package holds every input that reaches machine code**: its own text, the keys of what it imports, the optimization level, the bounds checks, the debug allocator, the target triple, the C inputs, the standard library and the compiler version, so no build ever reads an object written under other promises. The stages, and the timings they start from, are in `docs/incremental/README.md` | decided (owner) |
| D57 | **The build writes the entry a harness needs; the language says nothing about which allocator a call carries.** `duxc test` compiles a program once into one object that holds every `#[test]` function, then writes one small object per test whose whole body is the entry, and links the two (D56, phase 0). The call from that entry to the test crosses an object boundary, so it must carry the hidden allocator exactly as a call inside one program does (D10). A spelling was offered for it — `extern "dux"`, or an attribute marking a Dux-ABI extern — and is refused. The hidden parameter is not a fact a declaration states: it follows from what the allocation analysis said about the definition, so a hand-written declaration would have to repeat that decision in the object it writes. Get it wrong by one parameter and the two objects disagree about a call, the linker says nothing, and the heap finds out later; making the spelling public puts that trap in front of every program that links against its own code, and teaches a concept whose only honest user is a test harness. So the emitter writes both sides of the boundary, declaring what it calls with the signature it would have given the definition. Three rules keep the split honest. **The entry is built from the test's own declaration, never from its name**, so two objects cannot disagree. **The shared object is compiled with its test functions named as roots**, because what a program never reaches is never built (D56), and a test is reached only by a harness that does not exist yet. **What `main` does is done where the runtime lives**: the build writes one harness function per test into the shared object, binding the root context, arming the leak report, turning an `Err` answer into the verdict trap and returning 0, and the entry is the single call that reaches it, so a test runs exactly as `duxc run` runs it (M7) and the one call crossing the boundary carries no hidden parameter to disagree about. The steps, and the proof each one carries, are in `docs/incremental/test-entry.md` | decided (owner) |

---

## 13. Open items

### 13.1 Syntax, needing the owner's ruling (mirrors `example/README.md`)

1. `[OPEN-1]` Two leftovers from the owner's edit pass: (a) typed declarations normalised to
   `x: T = value` (one place read `x: T := value` — intentional?) and (b) package storage
   spelled `global hits: i32 = 0` (was `static`, deleted in review; confirm `global`).
2. `[OPEN-2]` Sum-type tag: default `u16` vs smallest fitting width.
3. `[OPEN-3]` Checked/unchecked variant access naming (`v.to(Variant)`, `v.as(Variant)`).
4. `[OPEN-4]` Integer-backed `enum` (discriminants, bitflags) — when does it come back?
5. `[OPEN-5]` Which error sugar remains, and in which milestone (`or else` / `or_return`); `?`, `.?` (D48) and `??` (D49) are written.
6. `[OPEN-6]` Receiver spelling: `self: *T` vs `&mut self` vs `^T`; and auto-`&` at call sites.
7. `[OPEN-7]` Function pointer type spelling `fn(i32) -> i32` vs Odin's `proc(…)`; closure literals are written (D51), whether a closure ever *captures* is open (fat `fn`, struct with data pointer).
8. `[OPEN-8]` `loop { }` vs `for { }`; ranges `0..n` / `0..=n` in `for`.
9. `[OPEN-9]` C `union` spelling (`#[c_union] union U { … }`).
10. `[OPEN-10]` Interpolation: positional `{}` + scope-captured `{name}`, mixed in one literal —
    or positional holes only?

### 13.2 Language / tooling, non-blocking (defaults will be adopted)

11. `[OPEN-11]` `fn main() -> i32` and a freestanding `_start` mode.
12. `[OPEN-12]` Non-ASCII identifiers: never, or Unicode XID later?
13. `[OPEN-13]` Character literal default type: `rune` or untyped-integer-adopting (examples assume the latter).
14. `[OPEN-14]` Bit-field syntax (`x: u32 : 5`?) and `#[repr(packed)]` semantics.
15. `[OPEN-15]` Link driver: shell out to `clang` (recommended) vs drive `lld` directly now
    that `lld` is installed.
16. `[OPEN-16]` Debug-info milestone split (line tables M2, full type DIEs M5, `lldb` smoke M7).
17. `[OPEN-17]` `dux.mod` format (TOML recommended) and dependency syntax.
18. `[OPEN-18]` **Closed by D53.** No `pub`: a name is open by default and `private` keeps one
    inside its package. `private` on enum variants and trait members is the `E0007` gap it leaves.
19. `[OPEN-19]` Test + assert spelling: `#[test] fn …`, `assert(cond)`, `assert_always(cond)`.
20. `[OPEN-20]` Which C libraries the interop corpus must survive — proposal: SDL2, GLFW,
    cglm, stb_image, SDL2_mixer, sqlite3, zlib, pthreads, and one `windows.h`-shaped stress
    header (Windows headers via `-D` stubs, since the box is Linux).

### 13.3 Closed on instruction (do not reopen without a decision)

Comptime interpreter / metaprogramming · traits · multi-return · global error set · nullable
`*T` · textual-IR-only build · `clang -ast-dump-json`-only importer · "no LSP" · "domain
unknown" · `unsafe` blocks · exceptions/unwinding · `[dynamic]T` and `map[K]V` built-in syntax.
