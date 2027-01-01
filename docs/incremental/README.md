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
| [parallel-parse.md](parallel-parse.md) | 0 | landed again, over the declarations |
| [packages-travel.md](packages-travel.md) | 0 | landed |
| [interfaces.md](interfaces.md) | 1 | half landed: the front end remembers what it said |
| [lazy-declare.md](lazy-declare.md) | 0 | landed: the declaration work promises, the module waits |
| [one-object-per-package.md](one-object-per-package.md) | 2 | open |
| [cache-key.md](cache-key.md) | 3 | started: whole-program keys |
| [flat-in-place.md](flat-in-place.md) | 0 | landed: the declaration work stops copying |
| [what-is-left.md](what-is-left.md) | — | the remaining work, and how big each piece is |

Two things in this table are worth knowing before you start one of them. The
front end, which is what a keystroke pays for, is now cheap for a program that
did not change: `duxc check` keeps what it said and says it again in 16 ms
instead of 142 ([interfaces.md](interfaces.md#the-first-half-done-without-touching-the-interfaces)).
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
| big: build — 150 packages, 9,227 declarations | 231 ms | 136 ms |
| big: check the same program | 135 ms | **16 ms** |
| big: twenty tests of it | 675 ms | 165 ms |
| fat: build — 3,002 functions, three reached | 113 ms | 75 ms |
| hello.dux: build | 45 ms | 15 ms |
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

After [packages-travel.md](packages-travel.md) and the shared module name, both
measured by running two binaries of this repository back to back in the same
minute — the machine drifts by ten percent over an hour, and numbers taken an
hour apart do not compare:

| What | before | after |
|---|---|---|
| `check` of the 150-package program | 145 ms | 139 ms |
| `build` of it | 296 ms | 292 ms |
| a build of 200 trait `impl`s called through 800 times | 641 ms | 626 ms |

An imported package's declarations move into the program instead of being copied
one declaration at a time, a module's name is one shared word instead of one
string per declaration, and a method call finds the trait impls of its own type
instead of reading all of them.

After [lazy-declare.md](lazy-declare.md), the declaration pass keeping a promise
instead of an LLVM function per declaration — two binaries of this repository,
same minute:

| What | before | after |
|---|---|---|
| `build` of the 150-package program | 245.8 ms | 229.9 ms |
| twenty tests of it | 684.6 ms | 667.2 ms |
| a build of 3,002 functions, three reached | 115.3 ms | 110.1 ms |
| `hello.dux` build | 44.8 ms | 44.2 ms |

The pass that gives every function its LLVM shape runs only for the functions
a call, an address or a root asks for.

## Where a debug build goes now

Measured inside the compiler, on the same program as the table above. Two of
these run on every core; the rest are one thread's work.

| What | ms | on every core |
|---|---|---|
| parse the 150 files the walk found | 31 | yes (118 ms on one) |
| bring the imported packages into the program | 2 | no (17 ms when they were copied) |
| prelude, and the one standard library package reached | 4 | no |
| collect the 9,227 names the program declares | 13 | yes (17 when one thread spelled them and two tables held them) |
| read every declaration against them | 12 | yes (34 ms on one) |
| type check every body | 48 | no |
| give each declaration the name its module lends it | 2 | no (32 when each was copied to be renamed) |
| decide who carries the allocator | 17 | the bodies yes, the name tables no |
| promise every function, with its signature | 21 | no (34 when the function itself was made with it) |
| write the 150 bodies the program reaches | 7 | no |
| delete what nothing reaches, write the object | 9 | no |
| link | 20 | no |
| start up, find the standard library, report | 15 | no |

Four of these are the same work the last phase of this plan should make
per-package and cacheable — the name collection, the declaration read, the type
check, and the declaration work the back end does for every package it
imports. One algorithmic opening is still open: deciding who carries an
allocator for bodies no call reaches. Promising a signature no call needs is
not one any more — [lazy-declare.md](lazy-declare.md) took it.

So a build of a big program is now about half front end, about a fifth the back
end's declaration work, and the machine code itself is the small part. That
balance is why [what-is-left.md](what-is-left.md) puts the front end's type
checker first among what remains.

### What a build cannot avoid

Two of the rows above are not the compiler's work at all, and they set the floor
for every build, including `hello.dux`:

| What | ms |
|---|---|
| start the process (`duxc version`, which does nothing else) | 6.6 |
| ask `clang` to link one small object | 18.0 |
| ask `cc` to link the same object | 12.5 |
| the same link with `-Wl,--gc-sections` | 18.6 |

`--gc-sections`, which is what keeps a debug object 104 KB instead of 6.8 MB,
costs well under a millisecond. The linker itself is the cost, and the compiler
asks for `clang` because that is the toolchain the C importer's bitcode comes
from. It can be told otherwise, and the whole corpus — 59 suites, the `c_import`
fixtures included — builds and runs identically with `DUX_LINKER=cc`: 42 ms to
34 ms for a `hello.dux` build, 245 ms to 237 ms for the big program. Whether the
default should change is a toolchain decision, not a speed one.

A build that was asked the same question before keeps its answer, which is what
[cache-key.md](cache-key.md) is for; the same program, asked twice:

| What | first build | kept |
|---|---|---|
| 150 packages, 9,227 declarations | 231 ms | 136 ms |
| the same program checked, not built | 135 ms | **16 ms** |
| twenty tests of that program | 675 ms | 165 ms |
| 3,002 functions, three reached | 113 ms | 75 ms |
| `hello.dux` | 45 ms | 15 ms |

This is [bench.sh](bench.sh) with `RUNS=12`, one sitting, one binary. A step that
claims a *change* measures it another way — two binaries of the repository run
back to back in the same minute — because the machine drifts by ten percent over
an hour and numbers taken an hour apart do not compare.

A test run was twenty-five builds of the pieces a test needs and is now a run of
twenty executables: what a test run may keep is the program object and each
test's entry, and what it may never keep is the running, which happens in a
process of its own every time.

What is left of a build that kept everything is the front end and the link: the
files are still read, parsed, named, typed and reported, because nothing less
answers "is this program well?".

That ordering says what the remaining phases are worth. Remembering the front end
([interfaces.md](interfaces.md)) is what stops an unchanged package being read,
parsed and checked again — the parse, the names, the reading and the checking
together, which is most of what a `check` spends. One object per package
([one-object-per-package.md](one-object-per-package.md)) is what stops a
package's declarations being named, grouped and promised by a build that reaches
a hundred and fifty of them, which is the declaration work's 85 ms. The key
([cache-key.md](cache-key.md)) is what makes either reuse safe, and the thing
that lets the editor keep its answers between edits.

What is left is architecture rather than algorithm, and
[what-is-left.md](what-is-left.md) sizes each piece of it: `dux_hir` is given a
whole program today because that was the cheapest answer while one module was the
whole answer; per-package objects need every merged symbol to be mergeable and
every global to have one owner; and the type checker's five passes end in a queue
whose order is part of what it computes, which is the one thing standing between
this compiler and a front end on more than one thread.
D56 decided the rule both steps work to — a package is rebuilt when its own text
or an imported interface changes — so what remains is the work, not the
decision.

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
