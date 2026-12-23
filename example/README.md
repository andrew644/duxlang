# Syntax examples — please edit these

Each file is a syntax probe for one area of the language, and each is a
directory holding the file it is named for — a program is a directory now, so a
probe may be more than one package. `docs/status.md` says what still waits on the
compiler. The fastest way to change the language is to change a
file here and tell me it is wrong. `fizzbuzz.dux` is the anchor: `fn`,
`for init, cond, step`, `println`, `$"..{}.."`.

**Your edits are folded in everywhere** (round 2): no `let`, no `mut`, `x := e` /
`x: T = e` / `x: T`, assignment is plain `=`, and pattern conditions
(`if Some(x) := opt`, `for Some(node) := cursor`) replace `if let` / `while let`.

| file | demonstrates |
|---|---|
| `hello/hello.dux` | minimal program, universe-scope `println` |
| `types/types.dux` | `const`/`global`, `:=` / `: T =` / `: T`, `[T, N]`, tuples, implicit widening, `as` |
| `strings/strings.dux` | `string` slices, `$"{}"` vs `$"{name}"`, `c".."`, `r".."`, text written between `#` marks, bytes/runes, `+` allocating |
| `structs/structs.dux` | `struct`, named-field literals, `impl` + receivers, auto-`&`, value copy, auto-deref |
| `sum_types/sum_types.dux` | Rust-shaped `enum`, `match` expression, guards, or-patterns, ranges, `..` |
| `option_result/option_result.dux` | `Option`/`Result` as predeclared enums, per-function `E`, `if P := e`, `never` arms, `?`, the chain written `.?`, and `??` standing in for what nothing is held |
| `pointers/pointers.dux` | non-null `*T`, `Option<*T>` as the only nullable, `for P := e`, `[]T` slices, `rawptr` |
| `memory/memory.dux` | hidden `context`, `make`/`makes`/`free`, arena rebinding, `#[no_context]`, `fn` pointers |
| `control_flow/control_flow.dux` | all loop forms, `loop`, ranges, a walk over a `next`, `if`/`match` as expressions, `defer` order |
| `generics/generics.dux` | `fn f<T>`, `struct P<A, B>`, `enum Either<L, R>`, `const N: usize` parameters |
| `traits/traits.dux` | `trait` with a default body, `impl Trait for Type` for a record, a sum type and a built-in, a generic `impl`, bounds `T: Ord`, a call that spells its trait out, the four traits the prelude brings answered by hand, and a parameter written `impl Show` |
| `c_interop/c_interop.dux` | `c_import ns { include: "head.h", }`, distinct `c_*` types, `T *` → `Option<*T>`, `extern "C"`, varargs |
| `bitwise/bitwise.dux` | `&` `|` `^` `~` `<<` `>>` and `|=` `&=` `^=` `<<=` `>>=`, a flag set of named `const`s written in the base that shows the bit, `flags & MASK != 0`, an untyped `1 << 40` |
| `arguments/arguments.dux` | an argument written `base=5` for the parameter `base`, names mixed with plain arguments, a method's receiver never named, a name out of its place refused, a parameter written with a default that the call leaves out |
| `data_tables/data_tables.dux` | `const` and `global` arrays: a table of words in read-only storage, `[v # n]`, `&table` as a slice, a `global` array written in place, an array copy |
| `visibility/visibility.dux` | three packages — the program, `ledger` and `play` — each writing `package` at its top: `import ledger`, `import ledger as book` bound inside another package, and the `private` names the ledger keeps to itself |
| `closures/closures.dux` | a `fn` written as a value, bound to a name and passed to a `fn` parameter, a comparator written inline for `sort`, a closure reading a `global` and calling file-level functions, and the capture that a bare address cannot carry |

## The rules these files assume

Decided across two review rounds, written down so a disagreement is easy to point at:

1. **Bindings (your edit pass, round 2).** `x := e` infers the type, `x: T = e` states it,
   `x: T` declares zero-initialised storage, and a bare `x = e` assigns to an existing
   binding. No `let`, no `mut` — bindings are mutable, and `p.field = v` through a pointer
   is ordinary assignment. Shadowing is legal in a nested block, illegal in the same one.
2. Condition position takes a **pattern**: `if Some(x) := opt { }`, `for Some(node) := cursor { }`.
   The block runs when the pattern matches (and binds its payload); otherwise control passes
   to the `else` block or the next statement. This replaced `if let` / `while let`.
3. Domain is games/engine work; no GC, no runtime, no borrow checker, no async in v1.
4. Odin-style implicit `context` (hidden trailing parameter) carries the allocator.
5. `*T` is never null. The only null pointer is `Option<*T>`, spelled `None`.
6. Sum types are Rust-shaped: one `enum` keyword, payload per variant, `match`.
7. One return value. Multiple results travel as a tuple.
8. Errors are `Result<T, E>` with a per-function `E`. No global error set, and no error sugar
   yet: propagation is `match` + `return`.
9. `c_int`/`c_long`/`c_char`/`c_long_double` stay distinct types; Dux code uses
   `i32`/`i64`/… and converts with `as`. Header-only C libraries are compiled, not skipped.
10. `panic()` prints and traps. No unwinding, defers do not run.
11. No metaprogramming: constant folding, `when`, and `const` generic parameters only.
12. libLLVM is linked through `inkwell` (feature `llvm23-1`, matches the installed LLVM 23.1.5);
    C headers are read through libclang. Both `-devel` packages and `lld` are installed.
13. Implicit numeric conversion exactly when the destination is lossless for the
    source (`i32 -> i64`, `u16 -> i32` free; `i64 -> i32`, `i32 -> u32` need `as`).
14. LSP is a goal, so the front end is arena-allocated, immutable and error tolerant.
15. A definition carries its body: a `fn` written here is written with a block, and a
    block with nothing in it (`{ }`) is a function that does nothing and comes back. A body
    that runs out under a declared result is still refused. A function that lives in a
    library is *declared* in an `extern "C" { }` block — which holds declarations and never
    a body.
15. Prelude: `Option`, `Result`, `List`, `String`, `HashMap` and the methods on primitives need
    no import. Everything else is reached through one: `import std.math`, and then `math.sqrt`.
15a. **A package is a name a file writes for itself** — `package game.render` on its first line,
    the dots being only how a person reads it. A build gathers the program's directory and every
    `--deps` root, so `import std.strings` names a package it already read; `as text` binds another
    word for it, in the file that wrote it and nowhere else. A package's own files may say the
    package's own word: inside `std.strings`, `strings.less(..)` is the function written there.
    A name is open unless it says `private`, which keeps it in the package that wrote
    it. `std` is the standard library's to give. A C header's declarations answer to a
    `c_import` namespace, written with its setup in a block — there is no `mod` and no `pub` anymore,
    and an old one written in a file is answered with what to write now.
16. **Statements end at a newline.** No semicolon is needed at the end of a line, and none is
    forbidden: `;` also ends a statement, and it is *required* between clauses that share one
    line (`for i := 1, i <= 100, i += 1`). A line that ends mid-expression continues on the next
    line (`x := 1 +` newline `2` is one statement), so wrapping long expressions is fine.

17. **Bitwise operators bind tighter than the comparisons** — `|` loosest, then `^`, then `&`,
    then the comparisons, then `<<` `>>`, then `+` `-`, and `~` with `!` and `-`. That is Rust's
    ladder, not C's: in C `flags & MASK != 0` compares `MASK != 0` first. A shift keeps the type
    of the value it steps, the count is only ever a count, and a count that reaches the width is
    a trap in the debug build and the low bits of the count in the release one.

## What the compiler does today

`cargo run -p duxc -- run example/hello/hello.dux` compiles `hello.dux` through LLVM 23 and runs it.
`duxc check <file>` lexes, parses, resolves and type checks without generating code. When a
program asks for something the compiler cannot compile yet, `duxc build` answers `E0007` —
*"… is not supported yet"* — which reports a gap in the compiler and never says the syntax is
wrong.

## Open items — rule on these ("all defaults" is a valid answer)

1. **Two leftovers from your edit pass.** (a) One typed declaration was written
   `mask: u64 := 0xff00` while the rest are `n: i64 = 4`; I normalised every typed
   declaration to `: T = value` and left `:=` for inference only — say the word if
   `: T :=` was intentional. (b) You deleted `static hits: i32 = 0`; package-level
   mutable storage now reads `global hits: i32 = 0` (Odin's keyword). Confirm
   `global`, or name it, or tell me globals are not a thing.
2. **Methods.** Rust `impl` blocks with `self` (copy) and `self: *T` (pointer
   receiver, call site auto-`&`). Alternatives: Odin's `fn (v: *Vec3) scale(…)`
   free functions, or Go's `fn (v *Vec3) scale(…)`.
3. **`&x` / `*p`.** Address-of and dereference read like C/Rust. Odin's `x^`
   postfix deref is the alternative. Also: no `unsafe` keyword anywhere — agree?
4. **Slices vs arrays.** `[T, N]` fixed arrays (Rust), `[]T` = `{ ptr, len }`
   value (Odin's `[^]T`), `&arr` and `&arr[1..3]` produce `[]T`. Note this
   differs from Rust, where `[T]` is unsized and `&[T]` is the fat pointer.
5. **`List<T>` / `HashMap<K, V>` as stdlib types** (with `context`), replacing the
   earlier `[dynamic]T` / `map[K]V` built-in-syntax default. Constructor
   `List<string>.new()` is clunky — candidates: `List::<string>.new()`,
   `make_list(string)`, or a keyword operator that builds one: `make List<string>()`.
6. **Function pointer type** `fn(i32) -> i32` and taking one with `&f`.
   Alternative: keep Odin's `proc(i32) -> i32` for the *type*, since `fn` now
   declares functions.
7. **Error sugar, partly written.** `?` walks a failure out of a
   function, `.?` reaches through an `Option`, and `??` stands in for what
   an `Option` does not hold (all in `option_result.dux`); `or else` and
   `or_return` remain unwritten. Which form, and when? (Pattern conditions
   already cover the single-variant case.)
8. **`loop { }` vs Odin's `for { }`**, and `0..n` / `0..=n` ranges in `for`.
9. **String interpolation.** `{}` = next trailing argument, `{name}` = read from
   scope, mixing allowed within one literal. Alternative: holes only, no capture.
10. **Integer-backed `enum`** (`enum Flags { Read = 1, Write = 2 }`, usable as a
    C enum / bitflags base) is deferred by your instruction. It stays deferred —
    but `c_interop.dux` needs *something* for C enums, so confirm: C enums import
    as "distinct integer type + named constants", and the Dux-side `enum`
    decision comes back later.

## Still missing from the surface (not decided, not invented here)

- `dux test` attribute (`#[test]`) and `assert`/`assert_always` spelling.
- Bit fields, `#[repr(C)]` / `#[repr(packed)]`, explicit alignment.
- `union` (C's overlapping members) — needed for C interop fidelity, currently unspelled.
- Char/escape rules for literals, `{}` vs `{0}` indexed holes, format specs (`{:>8.2}`).
