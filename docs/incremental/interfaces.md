# Remember the front end

State: open. Phase 1. Decision: D56, third rule: a package is rebuilt when its
own text changes or the interface of a package it imports changes. New crate:
`dux_meta`.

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
