# Incremental builds

D56 opens this work. D57 settles the first entry the build writes for itself.
This directory holds the plan in steps small enough to land one at a time. Each
step is one file. A file says what is decided, what the code must do, and how
the step is called done. A step ends green (`cargo test`, whole corpus) before
the next starts.

## The steps, in order

| Step | Phase | State |
|---|---|---|
| [strip-unreached.md](strip-unreached.md) | 0 | landed |
| [test-entry.md](test-entry.md) | 0 | landed |
| [lower-on-demand.md](lower-on-demand.md) | 0 | landed |
| [parallel-parse.md](parallel-parse.md) | 0 | landed |
| [allocation-scan.md](allocation-scan.md) | 0 | landed |
| [interfaces.md](interfaces.md) | 1 | half landed: the front end remembers what it said |
| [one-object-per-package.md](one-object-per-package.md) | 2 | open |
| [cache-key.md](cache-key.md) | 3 | started: whole-program keys |

Two things in this table are worth knowing before you start one of them. The
front end, which is what a keystroke pays for, is now cheap for a program that
did not change: `duxc check` keeps what it said and says it again in 16 ms
instead of 194 ([interfaces.md](interfaces.md#the-first-half-done-without-touching-the-interfaces)).
What is left of Phase 1 — an interface per package, so a *changed* package costs
that package alone — is decided work, not an open question: D56's third and
fourth rules already describe a compiler that rebuilds and keys one package at a
time.

Phase 0 needs no cache and no cache keys. It is a third to a half of the win at
a tenth of the risk of the phases after it, and phase 2 cannot work without it:
a package that lowers everything it imports would produce an object file for
everything, however little the program asked for. Phase 1 is the phase the
editor waits for, because the front end is the part a keystroke pays for.

## What one build does today

Every build reads and types the whole program again. What it may keep, when
nothing that reaches machine code has changed, is the machine code it wrote last
time ([cache-key.md](cache-key.md)). This is what a build that keeps nothing
spends its time on.

1. `Build::gather` reads, lexes and parses every `.dux` file under the entry
   file's directory, under every `--deps` root, and under `$DUX_STDLIB`. A
   package nothing imports is parsed all the same.
2. The standard library travels inside the compiler as source text
   (`dux_std::packages`), so every build parses it again.
3. Every package's declarations are merged into one flat `Program`, and
   `dux_hir` resolves and types that one program.
4. `dux_codegen` lowers that program into one LLVM module, every function of
   every imported package.
5. One object file is written to `.dux-cache`, and the link runs.

Two things are kept. The C translation units a `c_import` names are keyed by the
content of everything clang saw (`build_c_bitcode`), and the object and
executable of a build that asks the same question as last time are kept whole
(`crates/dux_driver/src/key.rs`).

## Measuring it

Two files here do the measuring, and neither is checked in with anything to
measure: `make-bench.py` generates three programs under `/tmp/dux-bench`, and
`bench.sh` times them with `hyperfine`, twelve runs, the median reported.

    python3 docs/incremental/make-bench.py
    DUX=target/debug/duxc sh docs/incremental/bench.sh

This is what it said on the machine these steps were measured on, with a debug
build of the compiler:

| | nothing kept | everything kept |
|---|---|---|
| big: build — 150 packages, 9,227 declarations | 348 ms | 194 ms |
| big: check the same program | 196 ms | **16 ms** |
| big: twenty tests of it | 794 ms | 226 ms |
| fat: build — 3,002 functions, three reached | 128 ms | 79 ms |
| hello.dux: build | 45 ms | 14 ms |
| hello.dux: run | — | 15 ms |

The row an editor feels is `check`: it is the one verb a keystroke runs, and it
is now the cheapest thing in the box when nothing was said to change.

## Numbers

Measured on the dev box, best of three runs, with a `duxc` built in debug mode.
The big program is generated: 150 packages, 84,000 lines, 9,000 functions, and
`main` calls 150 of them.

Before this work:

| Program | `check` | `build` | `build --release` |
|---|---|---|---|
| `hello` | 16 ms | 51 ms | 69 ms |
| big program | 376 ms | 2.36 s | 4.22 s |

- `hello` calls one function, and its object file holds 84 of them. The rest
  are trait implementations the prelude writes for `bool`, `f32` and friends.
- The big program lowers 9,000 function bodies for 150 calls, and writes a
  6.8 MB object for a 2.4 MB executable.
- `duxc test` pays for the whole program per `#[test]` function. One test in a
  file of its own costs 90 ms.
- `duxc lsp` runs the whole front end from disk for every change, every hover
  and every go-to-definition.
- Nothing runs on a second thread.

After [strip-unreached.md](strip-unreached.md):

| Program | `check` | `build` | `build --release` |
|---|---|---|---|
| `hello` | 16 ms | 45 ms | 48 ms |
| big program | 369 ms | 1.90 s | 1.95 s |

- `hello`'s object file holds 4 functions instead of 84.
- The big program writes a 104 KB object instead of a 6.8 MB one, and its
  executable is 50 KB instead of 2.4 MB.
- One test in a file of its own costs 77 ms instead of 90 ms.
- What is left of the big debug build is the front end (369 ms) and the
  lowering of every body, reached or not.

After [test-entry.md](test-entry.md), for `duxc test`:

| What | before | after |
|---|---|---|
| one test, alone in a file | 13 ms | 10 ms |
| twenty tests in one file | 790 ms | 475 ms |
| twenty tests of a program of 3,000 functions | 4.56 s | 0.68 s |

The program is lowered, optimized, passed and written once for a run instead of
once per test.

After [lower-on-demand.md](lower-on-demand.md), on a program of 3,002 functions
where three are reached:

| What | before | after |
|---|---|---|
| one debug build | 5.05 s | 2.05 s |
| twenty tests of that program | 5.48 s | 2.53 s |
| `hello` debug build | 37 ms | 35 ms |

The front end of that program takes 76 ms, so what is left of the 2.05 s is the
promising of 3,002 functions and the working out of their signatures, the C
bitcode, and the writing of the object. That is what
[interfaces.md](interfaces.md) and [one-object-per-package.md](one-object-per-package.md)
are for. `hello` does not move: it reaches almost everything it declares.

After [parallel-parse.md](parallel-parse.md), on a program of 150 packages,
9,000 functions and 54,605 lines, on eight cores:

| What | before | after |
|---|---|---|
| `check` | 247 ms | 169 ms |
| `build` | 819 ms | 774 ms |

The files of a build are read and numbered in walk order and parsed on a
thread pool, and the merge back together happens in that same order, so the
report cannot depend on which thread finished first.

After [allocation-scan.md](allocation-scan.md), the walk that decides which
functions carry the allocator having stopped asking the whole program a question
one name can answer:

| What | before | after |
|---|---|---|
| one debug build of the 150-package program | 782 ms | 326 ms |
| one debug build of 3,002 functions, three reached | 2.05 s | 0.12 s |
| twenty tests of that program | 2.53 s | 0.61 s |

## Where a debug build goes now

The same program, measured inside the compiler:

| What | ms |
|---|---|
| read and merge the 150 files | 17 |
| parse them, on every core | 76 |
| names, imports, types, checking | 48 |
| name and group the 9,227 declarations | 32 |
| decide who carries the allocator | 22 |
| promise every function, with its signature | 37 |
| write the 150 bodies the program reaches | 8 |
| delete what nothing reaches | 2 |
| run the optimiser | 0 (nothing runs at `-O0`) |
| write the object | 7 |
| link | 20 |
| start up, find the standard library, report | 15 |

So a build of a big program is about a third front end and about a third
declaration work, and the machine code itself is the small part. `hello.dux`
builds in 38 ms of the same box, most of which is starting up and linking.

A build that was asked the same question before keeps its answer, which is what
[cache-key.md](cache-key.md) is for; the same program, asked twice:

| What | first build | kept |
|---|---|---|
| 150 packages, 9,227 declarations | 329 ms | 176 ms |
| twenty tests of that program | 759 ms | 212 ms |
| `hello.dux` | 40 ms | 17 ms |

A test run was twenty-five builds of the pieces a test needs and is now a run of
twenty executables: what a test run may keep is the program object and each
test's entry, and what it may never keep is the running, which happens in a
process of its own every time.

What is left of a build that kept everything is the front end and the link: the
files are still read, parsed, named, typed and reported, because nothing less
answers "is this program well?".

That ordering says what the remaining phases are worth. Remembering the front end
([interfaces.md](interfaces.md)) is what stops an unchanged package being read,
parsed and checked again, which is the front end's 168 ms. One object per package
([one-object-per-package.md](one-object-per-package.md)) is what stops a
package's declarations being named, grouped and promised by a build that reaches
a hundred and fifty of them, which is the declaration work's 91 ms. The key
([cache-key.md](cache-key.md)) is what makes either reuse safe, and the thing
that lets the editor keep its answers between edits.

Both of the remaining steps are architecture rather than algorithm:
`dux_hir` is given whole programs today by design, [D53](../../DESIGN.md), and
per-package objects need every merged symbol to be mergeable. Those are decisions
as much as they are work, which is why everything that needed no such decision
went first.

## Rules every step must keep

These come from how the language and the test suite work today. A step that
breaks one of them breaks a promise, not just a build.

- The corpus pins stdout and stderr for every fixture. A rebuild of an
  unchanged program must print the same diagnostics in the same order.
- D53 keeps the diagnostics of an unimported package until something imports
  it. Held-back diagnostics are kept by any step that remembers things.
- The debug allocator and the bounds checks change generated code for the
  standard library. Anything that stores generated code is keyed by them.
- The debug runtime belongs to the host, so `--target` needs `--release`.
  Anything stored is keyed by the triple, so a cross build never reads a host
  object.
- Anything stored belongs to one compiler version. A build after an upgrade
  starts clean rather than trusting an object another `duxc` wrote.
- Nothing may depend on the order two packages are built in, so phases 2 and 3
  can build packages on more than one thread.

## Measuring

Each step file carries its own numbers when it lands. The two figures that
matter across all of it are the debug build of a big program after a one-line
change, and the time `duxc test` pays per test.
