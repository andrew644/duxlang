# The walk that decides who carries an allocator

State: landed. Decision: D56, though this is the plain-algorithm kind: the rule
was already right, the walk that carried it out was slow. Code:
`allocation_analysis` and `Scan`, in `crates/dux_codegen/src/lower.rs`.

## Why it mattered

After [lower-on-demand.md](lower-on-demand.md) the debug build of a big program
spent almost all its remaining time in the work the lowering does before it
writes a single body. Timed on a program of 150 packages and 9,000 functions:

| What | then |
|---|---|
| front end, all of it | 65 ms |
| naming and grouping the declarations | 32 ms |
| **the allocation analysis** | **476 ms** |
| promising every function, with its signature | 37 ms |
| writing the 150 bodies the program reaches | 8 ms |

The analysis decides which functions carry the hidden `context` parameter, and
[lower-on-demand.md](lower-on-demand.md) says it stays whole-program: the
parameter list of a function cannot depend on which bodies happened to be
lowered. It was reading the whole program, and reading it slowly.

## What was slow

Three things, all of them the same mistake of asking the whole program a
question that one name can answer.

- Every body copied two hash sets — the record fields written as `string`, and
  the functions written as returning `string` — because a body's own bindings
  change what those names mean on the way through. A copy per body is a cost of
  the whole program paid 9,000 times. A body now borrows both sets and keeps a
  map of what its own names mean, which is also how the old rule about a binding
  hiding a field of the same name survives unchanged.
- The growth walk asked, for every call written in every body, whether every
  name the program declares was that call or ended in a dot and that call — and
  built a fresh `String` to ask it, and did the whole sweep again whenever
  anything had grown. A call reaches `Point.show` when it says `show`, so the
  names a call can mean are written out once now: every name registers itself
  and every name after one of its dots. Growth then spreads backwards from the
  bodies that allocate, along edges built once, and the walk finishes.
- The flat program the lowering works on was deep-cloned twice: `Program {
  decls, ..program.clone() }` clones every body in the program and then throws
  the copy away to put the re-homed declarations in its place.

## Numbers

The dev box, a `duxc` built in debug mode, best of three:

| What | before | after |
|---|---|---|
| the analysis, 150 packages and 9,000 functions | 476 ms | 22 ms |
| one debug build of that program | 782 ms | 326 ms |
| one debug build of 3,002 functions, three reached | 2.05 s | 0.12 s |
| twenty tests of that program | 2.53 s | 0.61 s |

The whole corpus passes in both builds, which is the only proof worth having
here: a function that wrongly decided it needed no allocator would miscompile
somewhere in 584 fixtures.
