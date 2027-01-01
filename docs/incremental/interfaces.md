# Remember the front end

State: half landed, nothing blocking. Phase 1. Decision: D56, third rule: a
package is rebuilt when its own text changes or the interface of a package it
imports changes. New crate: `dux_meta`.

## The first half, done without touching the interfaces

Nothing in D53 stands in the way of this step; an earlier draft of this file
said it did, and that was a misreading. D53 decides what a package *is* — a name
a file writes for itself — and how imports and visibility work. It says nothing
about which stage of the compiler is handed what. What it deletes is the part of
a compiler that goes looking: no package search, no path resolution, no import
graph to walk, no cycle to detect. This step keeps all four: the graph comes
back as data the gather step already has, never as a search.

What it does need is the *front end* being allowed to remember what it said. An
unchanged program is reported as it was reported (D56's third rule), so
`dux_driver::said` writes the report itself
out under `--out-dir`, keyed by the text of every file the walk found and of the
manifest, by the roots it was given, by the verb, and by which compiler is
asking. `duxc check` answers out of that file when the measure matches.

Two things keep it honest:

- What is stored is the *rendered* report, not a description of it, so a replay
  cannot differ in a comma from the build it stands in for. The corpus of pinned
  stderr is the proof: every fixture says the same words from memory that it
  said when the work was done.
- A program that names a `c_import` or a `[cdeps]` is not remembered at all.
  Its report depends on a header file outside the walk and on what `pkg-config`
  answers, which this measure cannot see. Being slow beats being wrong.

`duxc check` of the 150-package program: **194 ms to 16.4 ms**, measured as the
median of twelve runs. The front end is now the cheap part of an edit loop even
though a package still cannot be analysed on its own.

## What it is worth, measured

Before it is started, a debug build of a 150-package, 9,227-declaration program
takes 326 ms on the dev box, and 168 ms of that is the front end: reading and
merging the files takes 17 ms, parsing them on every core takes 76 ms, and
naming, typing and checking takes 48 ms. A further 91 ms is spent naming,
grouping and promising the 9,227 declarations before a single body is written.
An unchanged package should pay none of it. The machine code itself — the 150
bodies, the object, the link — is untouched by this step, and is the smaller part
of the build.

The step reorganises `dux_hir`, which is given a whole program today because
that is the cheapest shape while one module is the whole answer
([DESIGN.md §6.1](../../DESIGN.md)). That is a property of the pipeline as it is
built, not a decision anybody made against the alternative: D56's third rule
already says a package is rebuilt when its own text or an imported interface
changes, and its fourth rule already speaks of *the key of a package* holding
*the keys of what it imports*. Both rules describe a compiler that works a
package at a time. What is left here is the implementation of a decision that is
already made, which is why it is written last in Phase 0 rather than first: the
wins that needed no argument at all went first, and they were worth more than
expected.

## What it does

An unchanged package is neither re-checked nor re-reported. Its interface, its
fingerprints and its diagnostics come out of `.dux-cache`, and only the packages
that changed are resolved and typed again. This is the phase the editor waits
for, because `duxc lsp` runs the whole front end from disk on every change,
every hover and every go-to-definition.

## Steps

1. Give each file a content hash, and each package the hash of its own files.
   Store them under `.dux-cache/<compiler version>/`.
2. Write `dux_meta`: the package interface, as bytes. It holds the exported
   signatures, the record layouts, the trait implementations, and the rendered
   diagnostics the package produced. Version the format with the compiler.
3. Stop merging every package into one flat `Program`. A package is resolved and
   typed against the interfaces of the packages it imports. This is the bulk of
   the phase: `dux_hir` reads one whole program today. D53 removed package
   *search*, not the fact that one package's names arrive in another, so the
   graph comes back as data the gather step already holds, not as a search: an
   import is still a statement about visibility, and a build still gathers every
   file it can see.
4. Re-check a package when its own files change or an imported interface
   changes. Replay the stored diagnostics for every package that did not change,
   in the order `dux_diag::order` gives today.

## How it is called done

- An unchanged program says exactly what it said: same text, same order, same
  exit code. Pin it by checking twice, once clean and once from the cache.
- A one-line change to one package re-checks that package and the packages that
  import it, and nothing else. Pin it with a fixture that counts what was
  re-checked, through a build flag that reports it.
- Every existing diagnostic fixture still passes, held-back diagnostics
  included, because D53's rule survives the cache.
- Numbers: `check` on the big program after touching one file, and the time
  `duxc lsp` takes to answer a hover after an edit.
