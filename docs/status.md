# Compiler status per example

Which `example/*.dux` files the current build compiles and runs, and what
each remaining gap is waiting for. A gap is a milestone, never a verdict.

| File | Status | Waits on |
|---|---|---|
| `hello.dux` | compiles, runs, ships `.debug_line` | — |
| `control_flow.dux` | compiles, runs; `match` in value position reads ranges, wildcards and guards | — |
| `types.dux` | parses; fixed arrays now lower | tuples `pair.0` (M3) |
| `structs.dux` | compiles, runs, `math.sqrt` and all — `std.math` is a file in this repo now | — |
| `pointers.dux` | compiles, runs; `Option<*Node>` is one word and the list walk is a pattern condition | — |
| `memory.dux` | compiles, runs — rebinding `context` to `mem.Arena` redirects the stdlib, the concatenation and a function that does not know; a nested block's scratch is destroyed on the way out, memory the arena never handed out falls through to the context behind it, and one `destroy` takes the block back | — |
| `strings.dux` | compiles and runs until `cstr.len()`: concatenation, byte slicing, raw, escaped and marked literals, `c".."` and `c#".."#`, `.len()`, `.bytes()`, `.runes()` — which decodes UTF-8 into `[]rune` — and `fmt.println` all lower | a `.len()` at a `rawptr`: the byte length of a C string, which needs a `strlen` rule of its own |
| `sum_types.dux` | compiles, runs; variants, payloads, guards, or-patterns, ranges and exhaustiveness all reach machine code, and the dispatch is the `switch` on the tag | — |
| `option_result.dux` | self-contained and pinned end to end: the predeclared `Option`/`Result`, matches that remap one error type into another, and pattern conditions that bind payloads; `std.prelude` hands every program `unwrap`, `expect`, `unwrap_or`, `is_some` and `is_none` | — |
| `generics.dux` | compiles, runs — `max<i32>`, `Pair<i32, string>`, `Either<string, i32>` matched, `zeros<4>()`, `sum(&[1, 2, 3])`, and `HashMap<string, i32>` with `insert`, `get(..).unwrap_or(..)` and `len`, the table and the method being prelude Dux | — |
| `c_interop.dux` | compiles and runs, every line of it: `stdio.h`, `string.h`, `stdlib.h`, `time.h` and a header-only `stb_image.h` fill their namespaces through libclang, the `time.h` namespace is a second `c_import` with its own `tm` record, the compiled translation unit carries the definitions `static inline` headers promise, `link` and `pkg_config` entries reach the link line, and the hand-written `#[c_name]` extern finds its symbol in a header the program named | the owned-copy `to_cstr` (everything else the headers held back is reported by `duxc cimports`, none silent) |
| `bitwise.dux` | compiles and runs, in the debug build and the release one: `& \| ^ ~ << >>` and their compound forms, a flag set built from named `const`s, a bit asked about with `flags & MASK != 0`, and an untyped `1 << 40` folded at compile time | — |
| `traits.dux` | compiles, runs, in the debug build and the release one — the four traits the prelude brings (`Show`, `Eq`, `Ord`, `Key`) answered by hand for a record and a sum type written in the example, a trait of the program's own with a default body, `Self` in a signature, a generic `impl`, bounds asked of a parameter (`T: Ord + Show`), a call that spells the trait out to say which of two it means, and a parameter written `impl Show` | — |
| `data_tables.dux` | compiles and runs, in the debug build and the release one: a `const` array of words read straight out of the binary, a `const` built with `[v # n]`, `&table` handed to a function that takes `[]u32`, a `global` array written element by element, and a copy that leaves the table alone |
| `closures.dux` | compiles and runs: a `fn` written where a value goes — bound to a name, handed to a `fn` parameter, written inline for `sort` and `algo.map` — most of them written without their types, which the place they land in and the calls that reach them answer, a closure that reads a `global` and calls file-level functions, a closure written inside another, and the closure that reads a local of its own function answered where it was written | — |

## Deliberate runtime gaps today

- **A closure is a function, not a captured environment.** A `fn` written where a
  value goes (`map(xs, into, fn (n) { .. })`) is lifted to a function of the scope
  that wrote it, and its value is that function's address — one word, the same the
  `&named_function` a stdlib callback already takes. It reads its own parameters
  and every file-level name. A body that reads a name of the function writing it
  — a local, a parameter, the receiver, a loop variable — says so where it was
  written (`E0116`) and asks to be passed the value as a parameter instead.
  Capturing would make the value an address *and* an environment, a shape no
  `fn(A) -> B` slot — nor C — can receive, so it waits for the closure type and
  the fat `fn` the roadmap names.
- **Concatenation temporaries are not reclaimed.** `a + b` and `$"{a} {b}"`
  allocate from the context, and only what is bound can be `free`'d. An arena
  behind the context — which is what the context is *for* — reclaims them in a
  block; the debug allocator reports them at exit instead.
- **Guard pages guard the tail.** The debug allocator maps every block flush
  against a guard page, so a write past the end of a block faults where it
  happens; a double free is caught against the per-block location table, and
  the exit report names the `file:line` each unreleased block was allocated
  at. A wild write *before* a block still lands in that block's own header,
  and a program holding more than 16 384 blocks live at once loses the
  per-location leak lines while keeping the tally.
- **A trap stops the program with a message.** A `match` whose arms could all
  decline — which the checker rules out, so it means a bug — stops the program
  with `dux: no \`match\` arm matched`; a debug-mode bounds check uses the same
  trap and names the `file:line` the index was written at. `panic(reason)`
  stops in that same voice and reports its own line — the furthest the runtime
  can see — which is what `Option::unwrap` and `Result::unwrap` stop with.
- **A sum type is not printable yet.** A `$".."` hole takes numbers, `bool`s,
  text, pointers and records (a record says itself field by field, since the
  compiler knows its shape); a variant prints nothing until the prelude gives
  the language a formatter.
- **The niche is `Option<*T>`'s alone.** DESIGN 4.3 also allows the spare tag
  bits of a small `Option<enum>` to hide a tag; only the pointer case is built,
  and only for the two predeclared enums, which is what 4.4 asks of the rest.
- **The tag is a `u16`, always.** `#[repr(u8)]` and `#[repr(i32)]` are how DESIGN
  says to override it, and an attribute argument that is not a literal does not
  parse yet, so neither the narrower tag nor its 256-variant error exists.
- **The jump table is for the plain shape.** A `match` whose arms each name one
  variant, and ask for nothing below it but names, becomes one `switch` on the
  tag. A guard, a literal, a range, an or-pattern, a variant written twice or a
  variant taken apart beyond its names is a chain of tests in the order written
  — correct, and one jump slower. Nested `match` lowers the same way, one switch
  per level where a switch can say it.
- **A record is matched whole.** `P { x }` names a variant, not a record: a
  `match` on a record takes a binder, a `_`, or an `else`, and destructuring a
  record through patterns is not in the design.
- **The standard library is written into the compiler.** `std.prelude` is read
  into every program — its declarations arrive bare, not under a namespace —
  and the `std.…` a program imports are answered by the binary it was built
  with, so no environment variable has to say where a standard library lives.
  A build script copies `std/` into `duxc` and `$DUX_STDLIB` still names a root
  to try first, which is how a standard library under development is tried out.
  A `std` package name a program writes for itself is refused, and the
  cannot stand in for the real one. Written there, in Dux: `Option::unwrap_or`,
  `is_some` and `is_none`; `List<T>`, growing through the context; `HashMap<K,
  V>`, open addressing probed by the builtin `hash`, and the methods a first
  five minutes reaches for: `first`, `last`, `push_all`, `remove`, `reverse`,
  `get_or`, `keys`, `values`. `std.strings` is the text package — order
  (`less`/`greater`), scanning (`find_from`, `find_last`, `count_matches`),
  byte classes, trims that answer views, an in-place rune walk, `Buffer`,
  `split_whitespace`, `join`, `replace`, one-allocation `repeat`, the whole
  parse family through `parse_radix` and `numbers`. `std.fs` reads and writes
  files that keep their NULs, cuts one owned `Lines` out of either a file or
  stdin, and answers `dir`/`base`/`stem`/`extension` as pure text. `std.sort`
  is a stable bottom-up merge, `std.search` asks whether-and-where, `std.algo`
  reshapes, and `std.math` carries the ring (`wrap`, `gcd`,
  `chinese_remainder`), the roots (`isqrt` that is exact where `sqrt(v as
  f64)` is not) and the counts.
- **A method reads its receiver through an address, so a receiver a call built
  gets one.** `make().scale(2.0)` puts the record in a slot of its own and
  borrows that; `"dux".len()` and `"dux".bytes()` do the same to a view that
  would otherwise live in registers. The temporary lives as long as the block
  that made it, which is where the value would have lived anyway.
- **The debug runtime belongs to this machine.** A cross build —
  `--target=<triple>` — compiles, and links, for the named triple; but the
  debug allocator asks for `mmap` and guard pages, which is this machine's
  idea of memory, so a cross build goes `--release`: the release runtime asks
  the target only for what every C runtime carries. Windows keeps its standard
  streams behind a call, `__acrt_iob_func`, and gets them that way.
- **The C ladder is its own rung (D18).** `c_int`..`c_ulong_long` and `c_bool`
  are distinct from Dux's integers: an untyped literal adopts them, `as`
  crosses to them and from them, and nothing else crosses for free — an
  `i32` is not a `c_int` where the widths agree, because an LLP64 build must
  not typecheck like an LP64 one. `c_float` and `c_double` are spelled
  straight to `f32` and `f64`. A C declaration checks the arguments it wrote
  down and lets the ones past them pass unchecked, setting `%al` the System V
  way for the `...`; a `string` and a `c".."` cross into pointer slots at the
  boundary and nowhere else; and a niche `Option<*T>` *is* its pointer, so a
  C `T *` arrives as "maybe nothing" with no wrapping tax.
  `#[c_name("symbol")]` fixes a link name in place, two declarations of one
  symbol share one function, and `std.c` turns C text into a `string` with
  `to_string` and `to_string_lossy`. `long double` crosses as `c_long_double`
  — the machine's widest C float, `x86_fp80` sixteen bytes here — sitting in
  records, passing by value the way clang passes it, widened from an IEEE
  float for free and narrowed only by a written `as`. What waits: the
  owned-copy `to_cstr`.
- **A header is a namespace of the program.** `c_import ctime { include:
  "time.h", }` hands the name to libclang, walks the declarations in the order the
  preprocessed header presents them, and spells them as Dux text — which the
  normal parser then parses, so the importer's output is ordinary source and
  the checker knows nothing special about it. `typedef` chains resolve to
  exact widths (`size_t` is `usize` because the mapping table says so, not
  because the platform agrees today), C enums arrive with the integer type
  clang assigned them, and a record whose fields cannot all cross — a union
  member, a function pointer, a bitfield — keeps its name and promises only
  pointers, which is exactly what an opaque forward declaration promised.
  Named headers are also *compiled*: clang lowers each one to bitcode at its
  optimization level and the translation unit links into the program, so `static
  inline` definitions and header-only libraries need nothing but the include.
  `duxc cimports file.dux [--json]` answers what crossed and names everything
  the header kept back — a `static` variable, a nonconstant macro, a macro
  body that is more than an expression — with a reason each. A function-like
  macro whose body *is* an expression over its parameters — arithmetic,
  bitwise, comparisons, `?:`, literals — crosses as a generic Dux function,
  the same duck-typed call the macro gave its users. An `extern` variable crosses as a
  `#[c_name]` global: a window on the C definition, read and written in
  place through the namespace that imports it. What waits on later passes:
  the `std.fs`-style conveniences built on top.
- **A library is named by the declaration that needs it.** `#[link(name = "m")]
  extern "C" { fn sqrtf(x: f32) -> f32 }` is how `std.math` says where its
  symbol lives, and the link line carries `-l m` because of it. A name a C
  header owns and a namespace wants for something else (`sqrt` for `f64` and
  `f32` both) is what `#[c_name("sqrtf")]` was built for.
- **A package is a name a file writes for itself.** `package gfx.shapes` at the
  top of a file, and `import gfx.shapes` in whatever wants it. A build gathers the
  program's directory and everything under it, plus every `--deps` root and the
  manifest's `[deps]`; the headers those files write are the whole set of names an
  import may reach, and there is no path to resolve and no cycle to look for. What a
  package declares is known as `shapes.Size`, `shapes.area`, `shapes.LIMIT` — its own
  files may say `shapes` too, and bare names reach them as well — and
  `import gfx.shapes as shapes` chooses the word *that file* qualifies them with: no
  other file of the program sees the alias. A name is open unless it says `private`, which keeps it in
  the package that wrote it; `std` is the standard library's to give, so a program that
  writes `package std.anything` is refused (D53). What waits: `private` marking a
  variant, a method or a field.
- **Bounds checks are for debug builds.** `xs[i]`, a string byte and a
  `from..to` range are checked against the view's count in a debug build and
  trap at the place the index was written; `--release` pays nothing, and
  `-bounds-check=on|off|auto` says which.
- **`defer` belongs to the block that wrote it.** A block — a function body,
  a plain `{ .. }`, an `if` branch, a `match` arm, a loop body — owns what it
  captured, fires it most recent first on the way out, and a `break` or a
  `continue` leaving a loop body fires that body's defers before it goes. A
  `return` replays the whole chain along its own path and leaves the stack
  standing for the paths that did not return.
- **A fixed array crosses the boundary whole.** A result and a parameter are
  the same story: the callee reads the array out of wherever it was standing
  and keeps a copy of its own in a slot, the caller builds it standing in a
  slot of its own, so `zeros<4>() -> [f32, N]` answers, `total(xs: [i32, 3])`
  copies, and mutating a parameter leaves the caller's array alone. `&xs` is
  still how one goes by address, and a C declaration that would take one by
  value is refused, because C has no such thing.
- **The context answers with its own functions.** An allocation or a free reads
  the allocator and the deallocator out of the two slots of whatever context is
  current, never a function the compiler picked at the call site — that is what
  makes `context = arena.ctx()` a redirect and not a decoration. `std.mem`'s
  `Arena` is ordinary Dux: its context is a record whose first field is the
  context, so the arena's address is the context's address, and memory it
  cannot serve or never handed out falls through to the context that was
  current when the arena was made. `free(NULL)` is a silent no-op, as in C.
- **A `fn` value is one word and a promise about its shape.** `&doubling` names
  the address of a `#[no_context]` function — a function that carries the
  hidden context has no address in that shape, and says so — and a call through
  the value is an indirect call shaped by the `fn` type, not by a name.
- **Untyped arithmetic adopts what a call asks for.** `4 * 1024`, folded from
  literals, is still the number when a `usize` parameter wants it (D17); a
  typed operand lands in the ordinary lattice and D25 rules from there.
- **A generic is code, not a function.** A generic `fn` is emitted once per
  distinct list of arguments some call gave it — `dux.max.i32`,
  `dux.max.f64` — and not at all for a generic no call asked for. A parameter
  the call cannot say is said at the call, since nothing vaguer can be
  emitted in its place.
- **A method says its own parameters, and the call answers them.**
  `impl Pair<A, B> { … }` and `impl Option<T> { … }` parse — a sum type is a
  type an `impl` extends too, and the predeclared enums are ordinary enums, so
  their methods are ordinary code — and each receiver that calls for a method
  gets that method emitted in its own types (`dux.Cell.i32.shown`,
  `dux.Option.string.shown`). A method may also say parameters of its own,
  beyond the `impl`'s: the receiver answers the `impl`'s and the arguments
  answer the method's — `Pair<i32, string>.beside.f64` is one function and
  `Tally.named<i32>` is another (`method_type_parameters.dux` and the generics
  example pin both). A parameter no argument can speak for is refused at the
  call. `impl<T> Option<T>` remains refused — it states the parameters twice,
  and Dux says them once, in the name of the type.
- **Ranges are loop-only.** `0..3` exists as a `for .. in` iterable, not as a
  value.
- **An interpolated hole holds no quotes.** `{f("x")}` does not lex; `{x}` and
  `{}` with trailing arguments do.
- **The debug info describes the program.** Every function carries its real
  signature — records with their fields and byte offsets, sum types as tag
  beside their variant payloads, arrays, slices, pointers and imported C
  records by their C names — and every binding, parameter and loop variable
  announces itself, so `lldb` prints `(Vec3) big = { x = 2, y = 4, z = 6 }`
  and `(Point) p = { x = 3, y = 4 }` straight out of the running program.
  and an `lldb -batch` smoke test stops the running program and reads
  those variables.

## What changed this session — the bitwise operators (D30)

`&`, `|`, `^`, `<<`, `>>` and `~` are in the language, with the compound
forms they assign. They were the first thing `xudlib` needed (its `L-1`):
every `Vk*Flags` argument in a generated Vulkan binding is a bitwise
expression, and none of them parsed.

- **The ladder.** `|` is loosest of them, then `^`, then `&`, then the
  comparisons, then the shifts. That is Rust's order, not C's: C puts the
  bitwise operators *below* the comparisons, which makes `flags & MASK != 0`
  a comparison against zero rather than a question about a bit. Dux's ladder
  makes it the question, and `~` sits with `!` and `-` at unary precedence.
- **A shift keeps the type it was handed.** `word << 1` is `word`'s width, and
  the count is read as a count and never converted: it must be a whole number,
  and the sign of the value decides whether the step shifts in sign bits or
  brings in zeroes.
- **A step off the end of the value is a trap, not a zero.** In the debug
  build a count that reaches the width of the value stops the program and
  names the `file:line`, in the same voice as the bounds check; the release
  build takes the low `log2(width)` bits of the count, which is what the
  hardware does. `tests/e2e/shift_out_of_bounds/shift_out_of_bounds.dux` pins both halves.
- **Untyped constants shift mathematically.** `const M: u64 = 1 << 40` folds,
  `const T: u8 = 1 << 12` says its number does not fit, and a `const` may now
  be built out of another `const` — which is how a flag set is written down.
- **Whole numbers only.** `bool` joins with `&&` and `||` and has no bits to
  meet, and a float has no bits either; both say so with `E0201`.
- **`>>` closes two type-argument lists at once.** `Option<Option<i32>>` needs
  the token split, so the parser owns its token stream now and splits a shift
  into the two angles it is spelled from when a `<` is still open; the
  condition-position rule counts a shift as those two `>` too, so
  `if x := f<T> {}` still reads the `{}` as a block.
- **The importer spells macros with bits in them.** `#define F(b) (1 << (b))`
  crosses as a generic `fn` instead of being reported as "more than an
  expression over its parameters", `#define FLAG (1u << 4)` folds to its
  number, and every pair comes back parenthesised so the text keeps C's
  grouping whatever Dux's ladder says. While that was open `strip_suffix` was
  reading the `f` of `0xff` as a float suffix and folding the literal to
  nothing — C puts `u` and `l` on integers and `f` on floats, and a hex digit
  spelled `f` is no suffix at all. `tests/e2e/c_flags/c_flags.dux` is the probe: the
  same flag expression computed by clang in a `static inline` and by Dux, and
  the fixture pins that the two answers are equal.

## What changed this session — what a float constant knows

`x * -1.0` in a function that results in `f32` said *a `f64` does not fit a
`f32` for free*, while `x * (-1.0)` and `x * 0.5` were fine. The checker had
the rule right — an untyped literal takes the type the place asks for (D17) —
and code generation had it in a shape narrow enough to miss the common
spellings: it looked through the operator for a **bare** `Expr::Float` and
handed that the other side's type, so a tree of literals (`-1.0`,
`1.0 / 3.0`, `2.0 * 3.0`) reached LLVM as `f64` and then failed to fit.

Code generation now asks the same question the checker asks — is this
expression *made only* of float literals and the arithmetic between them — and
if it is, the whole tree is built in the type the context asked for. A float
literal that has met another float literal is still a literal: `128.0 / 255.0`
written in an `f32` place is an `f32`, and `same(f32, f32)` takes it.

What did not change is the default. `half := 0.5` has no place to learn a type
from, so it is `f64` (D23) and a function that wants `f32` asks for
`half: f32 = 0.5`. `tests/e2e/float_constant_admits_the_type_wanted/float_constant_admits_the_type_wanted.dux` pins
both halves.

## What changed this session — a record writes its own package bare

`V.zero()` from inside the package that declares `V` said *`V` is not declared
in this scope*. A package's declarations are stored under where they live
(`g.V`, `g.V.zero`) and the bare name is only how the package writes them, so
the lookup for a call on a *type* never went home: it tried `V.zero` in the
free functions, missed, and then read `V` as a value. The record case is now
resolved at home in the checker and in code generation, which is what makes an
associated function able to call its own record's siblings — the shape
`xud/math`'s `Vec3.zero()` inside `Vec3.normalized()` is built from.

From outside, `mod.V.zero()` worked before and works now.
`tests/e2e/associated_from_home/associated_from_home.dux` is the probe.

## What changed this session — a bracket ends the ambiguity

A struct value is an identifier followed by `{`, and a control-flow head is
exactly where that reads as a block: `if ready { .. }` must not read
`ready { .. }`. Dux settled that by switching struct values off through a
head. This session narrowed the switch, because the same rule was silencing
struct values the head could not have meant:

- a `match` subject carrying a call whose argument is a struct value —
  `match pick(Size { w: 9, h: 4 }) { .. }`
- an index written with one, a tuple element, an array literal, and a
  struct value's own field values, nested
- a hole of a `$".."` string holding one: `$"{area(Size { w: 6 })}"` ended
  the hole at the struct value's `}`

The rule is now the honest one: inside `(..)`, `[..]` or `{..}` a `{` opens a
value and never a block, because the closing bracket says where the expression
ends. Only a head's outermost expression keeps the suppression, and it is the
one place the two readings are genuinely ambiguous.

`tests/e2e/struct_value_inside_a_bracket/struct_value_inside_a_bracket.dux` walks all five shapes, in the
debug and the release build.

## What changed this session — `const` and `global` arrays (D31)

A fixed array is a value type, and file scope now treats it like one:
`const WORDS: [u32, 3] = [1, 2, 3]`, `const HALVES: [f32, 4] = [0.5 # 4]` and
`global SCRATCH: [u8, 6] = [0 # 6]` all declare, and `&WORDS` is a `[]u32`.
This was `xudlib`'s `L-5`: its generated SPIR-V table is a `const` array of
words handed to `vkCreateShaderModule` as a pointer, and until now the only
way to carry those bytes was a generated C header.

- **A `const` array is one object in read-only storage.** The literal is
  finished at compile time — each element folded into the declared element
  type, refused if it does not fit or if the literal is longer than the
  length — so the table costs the program nothing to start and nothing to
  copy, and reading a word of it is reading the binary.
- **`&` of a table is the same view `&` of a local array is**, including
  through a package: `spirv.WORDS` reaches the table, `&spirv.WORDS` is the
  slice, `&spirv.WORDS[0]` is the pointer a C call wants. The checker learned
  to type a `const` or `global` read through the package that declares it,
  which is the same fact the C-interop bindings lean on.
- **A `global` array is the same shape with storage.** Elements assign the
  way fields do, so a scratch buffer needs no accessor functions.

The empty cases are the ones that earn their keep: an all-zero table is the
commonest initializer there is, and it was exactly the one the first build
emitted with the wrong type. `tests/e2e/const_arrays/const_arrays.dux` pins a zero table,
a zero `global`, a table read through its package and a copy that leaves the
original alone, in the debug and the release build; `array_longer_than_its_type.dux`
pins the refusal.

## What changed this session — the standard library faces its Advent (D34–D36)

The driving use case for this pass was the Advent program — read a puzzle
input, cut it into numbers and words, put them in a `List`, sort and search
them, print the answers — and the library is now complete against it.
`docs/stdlib.md` is the design; `tests/e2e/aoc_calibration/aoc_calibration.dux` is the proof,
reading `input.txt` by its short name, the same kind of input arriving on
stdin, and one pair of pinned answers coming from both.

- **`[]u8` and `string` cross with a written `as` (D34).** The cast rebuilds
  the view from its own two words — no copy, no `strlen` — so `fs.read`
  counts what it read (a file's embedded NUL keeps the bytes after it) and
  `strings.Buffer` answers its storage as text. `bytes_and_text` pins the
  round trip; `[]u32 as string` stays refused.
- **`duxc run` hands the program its stdin (D36), and the harness grew
  `//@stdin` and `//@cwd`**, so "all of stdin" and "a file by its short
  name" are pinned in both builds.
- **The prelude learned the methods every program reaches for first:**
  `Option::unwrap`/`expect` over the panic runtime, the seven `Result`
  methods, `List::first`/`last`/`push_all`/`remove`/`reverse` and
  `HashMap::get_or`/`keys`/`values`/`remove` (backward-shift deletion, no
  tombstones). Finding it out, `HashMap::keys` caught a checker gap: a
  value-receiver `self` inside an instantiated generic was typed as nothing.
- **`std.strings` grew to the whole text toolbox:** scanning
  (`find_from`/`find_last`/`count_matches`), byte classes as `u8` predicates,
  trims that answer views, `rune_count`/`for_each_rune` decoding in place
  (an allocation the caller can name is one it cannot free), `Buffer` as the
  one growable span with one `destroy`, `join`/`replace`/`repeat`/`to_upper`/
  `to_lower` standing on it, and the parse family from `parse_i8` through
  `parse_radix` to `numbers("x=2, y=-4") == [2, -4]`. `repeat` no longer
  allocates one string per copy — the old leak count in `strings_lib` was
  the pin that said so.
- **`std.fs` owns "the file, as lines":** one `Lines` record keeping the text
  alive under its views, one `destroy` for both; `read_stdin` walking 8 KiB
  steps to the end of the pipe; `size`, `append`, and `dir`/`base`/`stem`/
  `extension` as pure text on the name.
- **Three new packages and a numeric toolbox:** `std.search` (the operator
  forms and the callback forms, `binary_search`/`lower_bound` stating their
  sorted precondition), `std.sort` (stable bottom-up merge, one scratch
  allocation, in place through the view — the slice is the interface),
  `std.algo` (output into the caller's `*List`, `dedup` answering a length,
  `rows` handing out row-views of a flat grid), and `std.math` grown from one
  `sqrt` to the ring (`wrap`, `gcd`, `extended_gcd`, `chinese_remainder`), the
  exact roots (`isqrt` by Newton over division — `sqrt(v as f64) as i64` is
  the classic wrong answer), factors and the counts.
- **Every package keeps the same house rules (D35):** view-or-owned said in
  the comment's first word, `#[no_context]` on everything that allocates
  nothing — which is what gives a comparator its address — failure as a
  value, and `destroy`/`del` on the caller's side of every boundary. The
  fixtures keep the debug allocator silent about all of it.

## What changed this session — `for` reads a condition too (D37)

`while` is out of the language. A loop that runs while a `bool` holds is
`for cond { }`, which is how the other three `for` shapes already read: what
stands before the `{` is what the loop runs on — a condition, a counter
(`for i := 0, i < 3, i += 1`), or what a collection gives up (`for v in xs`) —
and `for { }` stands before nothing and runs until its body says stop.

- **The pattern condition came with it.** `for Some(node) := cursor { }` binds
  in the head exactly where `while Some(node) := cursor { }` used to, so
  `if P := e` and `for P := e` are still the two spellings of a pattern
  condition (D27), and the walk of a niche-linked list did not change shape.
- **`while` stays reserved, and says what to write instead.** The word is
  still a keyword, so an old program is refused by name — *there is no
  `while`: a loop over a condition is written `for cond { }`* — instead of
  being read as an identifier it has never seen. `while_is_not_a_loop.dux`
  pins the refusal in both builds.
- **The head is told apart without guessing.** A `for` whose clauses bind or
  step (`for i := 0, i < 3, i += 1`) is still the three-clause loop, `in` is
  still iteration, and anything else that runs straight into the `{` is the
  condition — including a pattern, whose `:=` is only a condition binding
  when no top-level `,` came before it.
- **`for_condition.dux`** pins the whole family running: a `bool` binding, a
  comparison, `continue` and `break` inside a condition loop, a pattern
  condition counting down through `Option<i32>`, and `for { }` leaving by
  `break` — in the debug build and the release one.

## What changed this session — a definition carries its body (D38)

A `fn` with nothing between its braces used to compile to nothing at
all: the emitter took an empty body for a declaration and passed the name
by, so `duxc check` said *no errors* and the link reported `undefined
reference to 'nothing'`. Two doors led there, and each is shut:

- **A `;` where a body belongs is refused.** `fn elsewhere();` is a
  declaration, and only an `extern` block spells one.
- **An `extern` block refuses a body written inside it**, which was a
  definition nobody compiled and the same undefined symbol waiting to
  happen.

The emitter no longer decides that an empty body means "declared
elsewhere": a function that reaches it is defined, however little it does,
and only `extern` declarations stay out of the object file.
`return_says_nothing.dux` pins a do-nothing function compiling, linking and
running; `bodiless_function.dux` pins the refusal.

*Later:* the checker's third door — a blank body refused as `E0206` — was
opened again. `{ }` is a body that says do nothing, it compiles to a
function that does exactly that, and `E0206` is retired with its number
unspent. `a_blank_body_is_a_nop.dux` pins the nop and
`a_blank_body_owes_what_it_promised.dux` the one case it cannot answer: a
blank body under a declared result.

## What changed this session — a comment written over several lines (D41)

`//` was the only spelling a comment had, so anything worth more than a
line was squeezed into one or left out. `/* */` is the second spelling:
it runs over as many lines as it takes and holds another `/* */` inside
it, so a reader may comment out a block of code without editing the
comments that block already carries.

- **The two spellings hide what they say they hide.** A quote inside a
  comment is comment and a slash inside a string is text, in both
  directions.
- **A `/*` that never closes is `E0009`**, said once at the `/*` that
  opened it — *a `/* */` comment is missing its closing `*/`*, pointing at
  the opening — and the rest of the file is read as comment, so everything
  written before the mistake is still checked.
- **A newline inside a `/* */` is the newline the reader pressed.** It ends
  the statement it sits in, exactly as a newline outside a comment does, so
  where a statement begins and ends is still read off the lines.
- **The formatter keeps a block comment line for line.** It moves the block
  to the indentation of the code around it and leaves the lines beneath the
  `/*` where they stood beside it; a block buried inside one line the
  printer flattened is reported, and the file is left as it was found.

`a_block_comment_holds_the_lines_it_wraps.dux` pins a program full of both
spellings compiling, running and printing what it should.

## What changed this session — a variant's payload is owed in full (D42)

`match` was already required to reach every variant, but a variant named
with a payload was counted as covered as soon as it was named at all:
`Status::Warn(1) => ..` closed `Warn(i32)` entirely, so every other number
fell through to nothing.

- **A pattern reaches only as far as it is written.** Testing a value
  inside a payload — a number, a range, one field of a record payload —
  reaches part of that variant, and the rest is owed: `Status::Warn(_)`,
  `Status::Fail(false)`, `Shape::Rect { w: _, .. }`. A hole is spelled as
  the arm that would close it, so the help line writes code that compiles.
- **A `bool` carried by a variant is counted both ways.** `Flag(true)`
  alone owes `Flag(false)`, named exactly.
- **A hole inside a hole is spelled through.** `Option<Option<i32>>`
  matched with `Some(Some(x))` and `None` is told as
  `Option::Some(None) is not covered`; a variant nobody named is told as
  the pattern that names it and everything it holds — `Shape::Rect { .. }`,
  `Boxed::Number(_)`.
- **Combinations are not walked.** A variant carrying more than one thing,
  tested in more than one of them at once, is taken to be reached whole.
  The checker says nothing rather than claiming a hole it did not find.

`a_match_that_owes_what_a_variant_carries.dux` pins the refusals, and
`a_match_may_test_what_a_variant_carries.dux` pins the program that names
every value running and printing what it should.

## What changed this session — a `for` walks what hands out its items (D43)

`for v in xs` walked a range, an array, a slice or a string, and nothing
else: a `List` was answered by `.slice()` and a type of the program's own
could not be walked at all, however it handed out its items.

- **A value that hands out one item at a time is walked by asking it.**
  The loop holds the value in a place of its own and asks it for the next
  item until the answer comes back `None`, binding the loop variable to
  whatever each `Some` carried: `for name in names.iter()`,
  `for n in ticks`. A walk is any value with a `next` answering
  `Option<T>`.
- **The `next` has to move the value along.** One that takes `self` by
  value is handed a fresh copy every round and never gets past its first
  item — a loop that never ends, refused rather than compiled:
  *a walk that starts from a copy never gets further*. Only
  `fn next(self: *Self) -> Option<T>` walks.
- **What cannot walk is told what can.** A `Point`, a number, a record
  with no `next` is refused where the loop names it, and the help names
  the five things a `for` walks. A `next` that answers something other
  than an `Option` is refused the same way, with what it answers written
  out; so is `for place, item in walk`, which has no places to count.
- **The walk is the loop a program would write.** It becomes a `loop` and
  a `match` on `Some(item)` and `None`, so `break`, `continue` and a
  `defer` written in the body keep the rules they already had, and a
  generic walk is walked once per thing it walks.
- **`List.iter()` is the library's walk.** It holds a view of the filled
  prefix, exactly as `.slice()` does, so a `List` grown or destroyed
  mid-walk leaves the walk holding memory that is no longer the list's —
  the standing rule for views, said in the comment where the walk is made.

`walks_a_value_that_hands_out_items.dux`, `walks_a_list_by_its_items.dux`
and `walks_a_walk_written_once.dux` run walks with their stdout pinned;
`a_value_that_hands_out_nothing_does_not_walk.dux`,
`a_walk_needs_a_next_that_moves_the_value.dux`,
`a_walk_needs_an_option_to_end_on.dux` and
`a_walk_has_no_places_to_count.dux` pin the four refusals.

## What changed this session — a whole number says which base it is written in (D44)

Hexadecimal was the only base a whole number could be written in besides
decimal, so a mask or a flag set was read as letters and digits that stand for
bits rather than as the bits themselves.

- **`0b` writes binary.** `0b11011` is `27`, and `0B` spells it the same way.
  The base is only how the digits are written: the number it spells is the
  same untyped constant it always was, so it pours into any integer type that
  holds it, in a `const`, an array, a shift or a call argument.
- **`_` spaces the digits out** — `0b1010_0101`, `0xff_00`, `1_024` — wherever
  a group of digits wants to be a group.
- **A digit the base cannot hold is refused where it is written.** `0b102` is
  not read as `0b1` with a `2` left over: the whole spelling is named, and the
  part that is not the number is named with it — *the digits of a binary
  literal are `0` and `1`; `2` follows the number*. A base written on its own
  is said the same way (`0b` holds no digits), a name written where its digits
  should be is refused by name (`0bxyz` holds no binary digit), and a number
  that reaches past `u128` is refused in the base it was written in.

`a_whole_number_says_which_base_it_is_written_in.dux` runs the bases and pins
what they print; `a_digit_the_base_cannot_hold_is_refused.dux` pins the
refusal, and the lexer's own tests pin the rest of the spellings.

## What changed this session — a text may be written over several lines (D45)

A banner, a template or a block of expected output had to be written as one
line with a `\n` between the lines it stood for, or stitched together a line
at a time. Neither spelled the text anyone was reading.

- **`"""…"""` holds a `string` over as many lines as it takes**, and
  `$"""…"""` does the same with holes in it. What is written between the marks
  is the text: no escape is read, so `\n` is a backslash and an `n` and a tab
  is a tab; a quote that comes one or two at a time is text; indentation is
  text; and the only thing that closes the text is three quotes in a row.
- **A newline inside the marks does not end the statement.** A call may hold a
  whole banner between its parentheses, and the statement ends on the line the
  marks close on. Nothing else about a statement changed: one written after
  the closing marks still needs its own line, or a `;`.
- **The plain spelling keeps what it was.** `"…"` still reads escapes and
  still ends at the first quote on its line — which is why a hole in `$"…"`
  cannot hold a string literal. Between three marks it can, since nothing
  there ends the text early: `$"""{said("hi")}"""` is the way to write that.
- **What the marks were, the formatter gives back.** An interpolation carries
  the marks it was written between, so `$"""…"""` is not quietly rewritten to
  `$"…"` (which would drop the lines and cut the hole at its first quote), and
  `"""…"""` comes back with its lines and its indentation exactly where they
  were put.

`a_text_written_over_several_lines.dux` prints a constant written between the
marks, a text with quotes in it, an interpolation whose hole holds a call and
whose holes land on different lines, and text whose indentation is the point;
`an_unclosed_three_quote_text_is_named.dux` pins the refusal of marks left
open. The lexer's tests hold the reading (lines, no escapes, one quote and two
at a time, where an opening is named when never closed), and the parser's hold
the marks through the formatter.

## What changed this session — an argument may be written with its parameter's name (D46)

Two parameters of the same type are indistinguishable at the call site, so
`draw(count, colour)` written the wrong way round compiled, ran, and said
nothing. A name in front of an argument settles which parameter the value is
for, where anyone reading can see it.

- **`pow(base=5, exponent=2)`.** The name is checked against the parameter
  written in that place. A name no parameter answers to is refused with the
  parameters named; a name standing where another parameter was written is
  refused saying where it does stand; a parameter is not given twice.
- **Names are optional and may be mixed.** `pow(base=3, 3)` is a call with one
  name on it, and `pow(3, 3)` is the same call. A name says which parameter its
  value stands for and nothing else, so it is not a binding, not a reassignment,
  and not a way of shuffling the arguments about: they keep the order the
  parameters were written, which is the order their values are computed in.
- **A method's receiver is never named**, because it was written before the
  dot: `point.moved(dx=2, dy=3)` answers the parameters that come after `self`.
- **The name is matched wherever the parameters are known**: a plain function, a
  method of a record or a sum type, a generic function or method, a method
  reached through a trait, and a declaration imported from C. Where they are not
  known the name is refused instead of quietly dropped: a call through a value
  (a function pointer carries no names), a built-in word like `print`, and a
  variant constructor — a payload is a type, and a payload written with fields
  is written with braces, which is where those field names belong.
- **A name inside a hole needs the hole to wear three marks.** `$"{say(word="hi")}"`
  ends at the quote, as it always did; `$"""{say(word="hi")}"""` holds it.

`an_argument_may_wear_the_name_of_its_parameter.dux` runs the spellings and
pins what they print; `an_argument_name_that_no_parameter_answers_to.dux` and
`arguments_go_in_the_order_the_parameters_were_written.dux` pin the two refusals
that matter most. The checker's tests hold methods, generics, traits, built-ins,
function pointers and variant payloads beside them, and the parser's hold the
name through the formatter.

## What changed this session — a parameter may be written with what it stands for (D47)

A call that writes every argument says what the caller already knew. The
frequent call and the obvious default end up written out over and over, and a
program of any size carries the same `false` in the same place a hundred times.
A parameter written with a value can be left out, and the call reads as the
question rather than as the whole setting.

- **`fn log(message: string, times: i64 = 1)`.** `log("hi")`, `log("hi", 2)`
  and `log("hi", 2, true)` are all the same function called three ways. An
  argument that a parameter was written to stand in for may be left out, and
  one that was not may not: a call leaving out too much is told which it owes,
  by name and type (`provide the argument `times: i64``).
- **Defaults go last.** A call leaves out the end of its argument list and
  nothing else, so a parameter written without a default after one written with
  a default is refused where it was written. A default cannot name a parameter
  of the same function either — the call has not supplied it — but it may name
  a constant, a global, or a call: `fn laid_out(inner: Box = default_box(),
  margin: i64 = WIDTH)`.
- **The value is made at the call, for that call.** Nothing written in a
  default is shared between two calls, and a name inside one is read as the
  function wrote it: a caller with a local of the same name as a global the
  default names does not steer it.
- **A default needs a body to stand in for.** A trait's method declaration, an
  `impl` of a trait, and a declaration imported from C take none, because there
  it is the interface rather than the body that says what a call owes; a
  function written with type parameters takes none either. A method of an
  `impl` written against the type's own shape takes them, receiver included —
  and the receiver is never left out, since it was written before the dot.
- **Names and defaults fit together.** `spaced(word="z")` names the argument it
  writes and leaves the one written with a default out; the name is still a
  check on the place, not a way of reaching past it.

`arguments_left_out_stand_for_what_the_parameter_was_written_with.dux` runs
functions, a method, a named argument, a `defer` and defaults built from a
constant, a call and a record; the refusals pinned at the end of the parameter
list, naming a parameter, and owing an argument are in
`a_default_written_before_a_parameter_without_one.dux`,
`a_default_that_names_a_parameter_of_its_own_function.dux`,
`an_argument_that_owes_itself_cannot_be_left_out.dux` and
`a_trait_writes_no_default_for_a_method.dux`. The checker's tests hold the
shapes a declaration may take; the parser's hold a default through the
formatter and the dump.

## What changed this session — a chain may be written through an `Option` (D48)

`?` already walks a failure out of a function. That is the wrong shape for the
common question, which is not "leave" but "what is at the end of this, if there
is anything at all" — and it cannot be written in `main`, or anywhere the
function answers with nothing. A mark written after the dot reaches *through*
the `Option` instead.

- **`found().?name`.** Whatever follows `.?` is walked only when the `Option`
  holds something; where it holds nothing the chain holds nothing and nothing
  past the mark is reached. The answer is an `Option` of whatever the last step
  reached, so a chain is worth writing wherever an `Option` is worth holding,
  and `main` needs no return type to write one.
- **A chain that ends in an `Option` answers with that one**, not with a box
  around it. That is what lets `.?` be written again in one expression:
  `board(7).?under.?value` is an `Option<i32>`, empty at whichever step found
  nothing to walk on.
- **The steps are ordinary steps.** A field, a numbered member, an index, a
  method — `held().?words[1]`, `picked().?doubled()` — and they are read exactly
  as the same steps written plainly are, so a field that is not there is said
  where it was written (`Counter has no field nope`). A `.` spent on `.?` is
  spent: what follows the mark is written without it. A statement boundary ends
  a chain, and a mark with nothing after it is refused where it stands.
- **A chain is a value, not a place.** `found().?name = "x"` has nowhere to
  write to — the chain made a fresh `Option` rather than reaching the record it
  came from — so it is refused where it is written.
- **Only an `Option` is reached through.** A `Result` hands its failure back
  with `?`, and a record, a number or a slice has no value held apart from
  itself, so `.?` on one is said where it is written.
- **Nothing about `?` changed.** The two marks answer different questions and
  are written where their own question is asked.

`a_chain_written_through_an_option_walks_only_what_it_holds.dux` runs fields,
an index, a method with a pointer receiver, a step written through a pointer,
and two marks in one chain, short-circuiting at each. The refusals are
`a_chain_needs_an_option_to_reach_through.dux`,
`a_mark_that_reaches_for_nothing.dux` and
`a_chain_answers_with_a_value_not_a_place_to_write_into.dux`. The checker's tests hold what a chain
answers with, including the flattening; the parser's hold a chain through the
dump and the formatter, which writes `a.?b` back as one mark.

Found on the way, and *not* fixed here: reading a slice field out of an
`Option` built by a function miscompiles the release build, and prints nothing
at all in the debug one — `held().unwrap().tags[1]` is wrong with no chain in
sight. `tests/e2e` avoids it and the rest of the corpus is clean; the shape is
a sum-type payload holding a `[]T`, which the release pins would not have
caught until now.

## What changed this session — what an `Option` does not hold may be stood in for (D49)

A chain reaches *through* an `Option`; `?` walks a failure *out*. Neither one
answers the question a caller asks most often, which is simply "what value do I
get if there is nothing there". A mark written after a value stands *beside* it
instead.

- **`found() ?? 0`.** The answer is what the `Option` holds, or what was written
  after the mark where it holds nothing. The stand-in is read only on the path
  that needs it, so it may do the work rather than be paid for and thrown away:
  `picked(1).?total ?? loud()` never calls `loud`, and `picked(2).?total ?? loud()`
  calls it once.
- **A stand-in written as an `Option` keeps the answer an `Option`**, which is
  what lets a row be written: `first() ?? second() ?? 0` stands in for the mark
  before it, and the last one answers with a value. A row reads from the left,
  and a statement boundary ends it — the next line is a new statement.
- **`??` sits below every other operator**, so each side is read as a whole
  expression: `a ?? b + c` stands in for the sum, and `low() + high() ?? found()`
  asks about the sum. It is written beside a chain as easily as beside a call:
  `picked(2).?total ?? 0` is an `i64` and nothing else.
- **Only an `Option` is stood in for.** A failure is not nothing — it carries a
  reason — so `tried() ?? 0` is refused where it is written and told to `match`
  the failure or hand it back with `?`. A record, a number or a slice holds no
  value apart from itself and is refused the same way. What a `Result` is asked
  for is `?`, which keeps the reason.
- **The value taken is read at the width the `Option` holds.** A number written
  to stand in takes that width rather than the one a bare literal would choose,
  so `found() ?? 0` on an `Option<i64>` is an `i64` and not a widening problem.

`crates/dux_parser/tests/coalesce.rs` holds the shape: where the mark lands, that
each side is read whole, that a line break ends the row, that a mark with nothing
after it is refused by name, and that the formatter writes `a ?? b` back the way
it was written. `crates/dux_hir/tests/coalesce.rs` holds what is answered with —
the value, an `Option` stood in for an `Option`, a row ending in a value — and the
refusals: a left side that holds nothing apart from itself, a stand-in of the wrong
type, a `Result` where nothing was asked for. The corpus runs
`what_a_doubled_mark_stands_in_for_is_read_only_when_there_is_nothing_to_take.dux`,
which prints a line from inside a stand-in and shows it appear once, on the path
that needed it, and refuses
`a_doubled_mark_needs_an_option_before_it.dux` and
`a_doubled_mark_does_not_stand_in_for_a_failure.dux`.

## What changed this session — a mark walks a failure out (D50)

`?` predates this session, but nothing pinned where it may stand or what happens
when it stands in the wrong function. It was walked through every position it can
be written in, and the two crossings it refuses now say why.

- **It stands anywhere a failure is worth handing back.** In a binding,
  as a statement of its own, inside a loop, inside a nested block, inside the
  hole of an interpolated text, and inside a generic function. A `defer` written
  in that function runs on the way the mark walks out — the fixture prints the
  line from the `defer` and the caller prints the failure, in that order.
- **An `Option` walked out by `?` owes a reason it does not have.** Writing
  `held()?` in a function that answers with `Result<i64, Bad>` was met with
  "needs an enclosing function that returns `Option`", which is true and useless:
  the function *is* the enclosing one. It now says `?` on an `Option` has no
  reason to hand back, that this function owes a `Bad` for the way out, and names
  `??` or a written `match` as the way to say what a missing value is worth.
- **A `Result` walked out into an `Option` would drop the reason.** The refusal
  reads: `?` hands out a failure that carries a reason, and `Option<i64>` has
  nowhere to keep it — `match` what it carries, or answer with a `Result`. A
  language that warns when a `Result` is thrown away does not do it on the way
  out either.
- **Where the failure types differ, the step is written.** `impl From` with a
  `from` teaches `?` the pairing once, next to the two types; a mark with no step
  written says which `impl From` it is asking for. That was already the rule and
  still is; it is now tested beside the crossings rather than alone.

`crates/dux_hir/tests/propagation.rs` holds all of it: the positions a mark may
stand in, the two crossings refused, a function answering with a plain type
refused, a value that is neither `Result` nor `Option` refused, and the written
step accepted where its absence is complained about. The corpus runs
`a_mark_hands_a_failure_out_of_the_function_it_stands_in.dux` and refuses
`a_missing_value_has_no_reason_to_hand_back.dux` and
`a_failure_keeps_its_reason_when_it_walks_out.dux`.

## What changed this session — a closure reads its types off the place it lands in (D52)

A `fn` written where a value goes used to have to write its types — `fn (n: i64)
-> i64 { .. }` — even where every place it could land in already said them. The
place is read now.

- **A slot says both.** `algo.map(&numbers, &squared, fn (n) { return n * n })`
  — the `fn(A) -> B` slot answers what `n` holds and what the closure answers,
  generics settled by the same call that hands the closure over. A void slot
  answers a closure that answers nothing.
- **A call answers a bound closure.** `loud := fn (n) { return n * 10 }` takes
  what `n` holds from the call that hands it a value, and the function answers
  what its `return`s answer, one answer joined from all of them. A closure
  written inside another is read the moment the outer body first needs what it
  answers, so a chain of them settles in the order the chain leans.
- **What one place answered, a second may not answer differently.** Two calls
  handing one closure an `i32` and a `string` are said at the second call; so is
  a body refusing the answer its slot asked for.
- **What nothing answers is said where the closure is written.** A parameter no
  call ever hands a value — including a closure calling itself, whose own shape
  cannot settle itself — earns `E0208`, `nothing tells this \`fn\` what \`n\`
  holds`, with the way out being to write the type where it is written.
- **Settled types are written back.** The check hands the program an AST whose
  closures carry their types as if the programmer had written them; codegen,
  the formatter and the debugger read declarations and know no word for
  inferred.

The checker suite `crates/dux_hir/tests/inference.rs` pins the slot, the call,
the nested chain and each refusal; the corpus runs
`a_fn_written_where_a_value_goes.dux`, most of its closures now unwritten, and
refuses `nothing_answers_an_unwritten_closure_parameter.dux` and
`a_closure_answering_two_different_ways.dux`.

## What changed this session — the blank lines a program was divided by

`dux fmt` printed the AST, and the AST knows nothing of blank lines, so every
one a program had been divided by was smoothed away: a body written in groups
came back as one long pile of statements.

- **A blank line is the program's, and the printer writes it back.** The
  printer knows the source each line it lays down stands for, so it knows when
  the program left a line empty between two of them — between statements of a
  block, fields of a record, variants of a sum type or arms of a `match`.
- **It stays where it was written beside a comment.** The blank line is placed
  by the place it holds in the source, so a comment written above the gap
  keeps the code above it and a comment written below keeps the code below.
- **One is plenty.** Several blank lines in a row are the same division said
  several times, and a block keeps no blank line at either end of it.

`a_program_divided_by_blank_lines.dux` pins a program written in groups
compiling, running and printing what it should, and the formatter leaving it
exactly as it was written; the formatter tests in `crates/dux_driver/tests/format.rs`
pin the run of blank lines, the comments on either side of one, and the ends
of a block.

## What changed this session — a text that holds a quote wears `#` marks (D54)

Three quotes held a text over lines and let a quote live inside it. `r"…"`
already held a text over lines, so the one thing three quotes answered for was
a quote inside the text — and a delimiter nobody can escape is a thin answer,
because a text of C, JSON or Windows paths is a text of quotes and backslashes
side by side. What a text wears now says what closes it.

- **`r#"…"#`, `r##"…"##`, `$#"…"#` and `c#"…"#` hold the text exactly as it is
  written**: no escape is read, a quote is text, indentation is text, and the
  text closes at a quote followed by as many `#` as opened it. A text written
  between marks runs over lines, and a newline inside it is text rather than
  the end of the statement, exactly as it was between three quotes.
- **`$#"…"#` is the interpolation that runs over lines**, and it lets a hole
  hold a string of its own — `$#"said {said("hi")}"#` — which is the other
  thing three quotes were for. `$"…"` still ends at the first quote on its line.
- **`r"…"` stays raw.** It ends at the first quote written to it and reads no
  `\"`, because a raw text that read `\"` could not write a text ending in a
  backslash — `C:\dir\` — and would not be raw. The text that wants quotes of
  its own wears marks.
- **One set of escapes, said once.** `"…"`, `c"…"`, `$"…"` and `'…'` read
  `\n \t \r \0 \\ \" \' \$` and refuse every other escape. `$"…"` had been
  copying its text out of the source, so `$"a\nb"` printed a backslash and an
  `n` and `$"\q"` said nothing at all; and `\{` opened a hole, where a brace
  written for itself is doubled — `$"{{n}}"`.
- **What the marks were, the formatter gives back.** A raw text and an
  interpolation carry the count they were written with, so `r##"a "# b"##`
  comes back exactly as it was written; the count rises only where the text
  held would close the text early.

`a_text_between_marks_holds_what_a_line_cannot.dux` runs marked texts, a text
whose marks are the point, a hole holding a call with a string of its own, the
escapes `$"…"` now reads, and a C text written between marks;
`a_text_written_over_several_lines.dux` prints the banners and the indentation
that used to need three quotes; `three_quotes_are_answered_with_the_marks_that_replace_them.dux`
and `an_unclosed_marked_text_names_the_marks_that_close_it.dux` pin the two
refusals. The lexer's tests hold the reading — marks, lines, no escapes, the
escape set `$"…"` now shares with `"…"` — and the parser's hold the marks
through the formatter.

## What changed this session — two words build memory, one gives it back (D55)

Four words stood where three do now. `new` and `make` differed only in how
many, `free` and `del` only in which shape the answer wore, so every caller
carried two pairings that say nothing and a view released by the wrong word
was a compiler message rather than a mistake.

- **`make(T) -> *T`** builds one zeroed cell and answers with a pointer to
  it; **`makes(T, n) -> []T`** builds `n` zeroed elements and answers with a
  view over them. The type still stands in the first argument, which remains
  the one argument read as a type rather than a value.
- **`free(owner)` gives back the one owner it is handed** — the pointer, the
  run, or the text an operation built. A number, a bool or a record holds
  nothing to give back and is refused where it was written, as are two owners
  written in one call.
- **`del` is gone**, and with it the second release idiom: `defer free(x)`
  is written wherever memory is owed, whatever shape it arrived in.
- **The old words answer for themselves.** `new` and `del` are ordinary
  names now, so a program that binds one for its own work is heard as
  itself; a program that only calls one is answered where it stands, with
  the word that replaces it named in its help.

`one_free_answers_every_owner.dux` gives back a cell, a run and a joined text
from one program and prints nothing on the way out;
`new_and_del_are_answered_with_the_words_that_replace_them.dux` pins the two
helps, and the resolver's tests that a program binding either word for itself
is heard as itself. The whole corpus — the stdlib, the examples and the
fixtures — speaks the three words.

## What changed this session — a record field can carry what it stands for

A record with a usual value for a field made every value write it, and the
interesting difference between two values was buried under the fields that
agree. A field can now be written with what it stands for, and a record
value leaves that field out.

- **`struct Counter { name: string = "counter", value: i64 = 0 }`.**
  `Counter {}`, `Counter { value: 3 }` and `Counter { name: "named", value: 9 }`
  are one record written three ways. A field written without a default is
  still owed: leaving it out is answered where the value stands, by name.
- **Any field may carry one.** A record value writes its fields by name, so
  a default does not have to sit at the end of the list the way a parameter's
  does.
- **The value is made at the record value, for that value.** Nothing written
  in a default is shared between two values, and a name inside one is read as
  the record wrote it: a local of the same name where the value stands does
  not steer it, the way a caller's local cannot steer a parameter's default.
- **A default names the outside.** It may name a constant, a global, or a
  call, but not another field of the same record — the value has not made
  those yet. A variant's fields write no defaults (a variant carries what a
  value hands it), and a `struct` written with type parameters takes none,
  because a default must answer to the field's own type and a type parameter
  has not been said yet.

`struct_field_defaults.dux` builds a record with every field left out, one
field left out, and none left out, and pins the words all three print.

## The editor's road

`duxc lsp` is the language server: JSON-RPC over stdin and stdout,
framed the way the protocol asks. A document that opens or changes is
read the way a build reads it, and the compiler's own diagnostics are
published against it — code, message, place. Hover says what a name is:
a function's signature, a record spelled out, the binding a local came
from. Go-to-definition lands on the name as it was written, and an
imported name lives where the import pointed: the answer crosses into
the other file.

## Testing today

`#[test] fn name()` marks a test; `dux test [paths]` compiles one
executable per test — the file's declarations plus a generated `main`
that calls only that test — and runs each alone. A trap, a bad exit or
a leak report in the debug runtime's parting words all fail the test;
everything else keeps running. A directory lends the `*_test.dux`
files under it at any depth, and no path means the current one. `assert_always(cond)` stops the
program where the condition says no in every build; `assert`
stands aside under `--release`.

The e2e fixtures speak beside `//@args`: `//@stdin <file>` feeds the program
a checked-in file through the pipe `duxc run` now hands down, `//@cwd <dir>`
runs it with a checked-in directory as its working directory, and both ride
the release road like every other directive. `tests/e2e/aoc_calibration/aoc_calibration.dux`
is the shape they exist for: a puzzle input read by its short name, the same
kind of input arriving on stdin, and answers pinned from both.
