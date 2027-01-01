# Remember the front end

State: half landed — see The first half, below. Phase 1. Decision: D56, third
rule: a package is rebuilt when its own text changes or the interface of a
package it imports changes. New crate: `dux_meta`.

## The first half, done without touching the interfaces

D53 says the middle does not hand a package description to the back end, and it
still says so. What it does not say — and what this step needed — is that the
*front end* may remember what it said. An unchanged program is reported as it
was reported (D56's third rule), so `dux_driver::said` writes the report itself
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

The step reorganises `dux_hir`, which is given whole programs today by design,
[D53](../../DESIGN.md). Per-package interfaces are the reversal of that design,
and it is the owner's decision as much as it is an implementation. That is why
this step is written last in Phase 0 rather than first: the wins that needed no
argument went first, and they were worth more than expected.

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
   the phase: `dux_hir` reads one whole program today, and D53 removed the
   import graph on purpose. The graph comes back as data, not as a search:
   an import is still a statement about visibility, and a build still gathers
   every file it can see.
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
