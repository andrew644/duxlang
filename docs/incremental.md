# Incremental builds

D56 opens this work. Before it, `DESIGN.md` §1.1 said the compiler would never
build incrementally. This file says what a build does now, what it must do
instead, and in which order the parts go in. Each phase ends green
(`cargo test`, whole corpus) before the next starts.

## What one build does today

Every build starts from nothing. This is what it spends its time on:

1. `Build::gather` reads, lexes and parses every `.dux` file under the entry
   file's directory, under every `--deps` root, and under `$DUX_STDLIB`. A
   package nothing imports is parsed all the same.
2. The standard library travels inside the compiler as source text
   (`dux_std::packages`), so every build parses it again.
3. Every package's declarations are merged into one flat `Program`, and
   `dux_hir` resolves and types that one program.
4. `dux_codegen` lowers that program into one LLVM module. It lowers every
   function of every imported package, not only the ones a call reaches.
5. One object file is written to `.dux-cache`, and the link always runs.

Only one thing is cached today: the C translation units a `c_import` names.
Their bitcode is keyed by the content of everything clang saw
(`crates/dux_driver/src/lib.rs`, `build_c_bitcode`).

### Numbers

Measured on the dev box, best of three runs, with a `duxc` built in debug mode.
The big program is generated: 150 packages, 84,000 lines, 9,000 functions, and
`main` calls 150 of them. These are the figures before any of this work.

| Program | `check` | `build` | `build --release` |
|---|---|---|---|
| `hello` | 16 ms | 51 ms | 69 ms |
| big program | 376 ms | 2.36 s | 4.22 s |

What those builds carry is worth as much as the timings:

- `hello` calls one function, and its object file holds 84 of them. The rest
  are trait implementations the prelude writes for `bool`, `f32` and friends.
- The big program lowers 9,000 function bodies for 150 calls, and writes a
  6.8 MB object for a 2.4 MB executable.
- `duxc test` analyses once, then lowers, emits, links and runs one whole
  program per `#[test]` function. One test in a file of its own costs 90 ms.
- `duxc lsp` runs the whole front end from disk for every change, every hover
  and every go-to-definition.
- Nothing runs on a second thread.

### After phase 0, step 1

The same programs once `drop_what_nothing_reaches` had landed
(`crates/dux_codegen/src/strip.rs`):

| Program | `check` | `build` | `build --release` |
|---|---|---|---|
| `hello` | 16 ms | 45 ms | 48 ms |
| big program | 369 ms | 1.90 s | 1.95 s |

- `hello`'s object file holds 4 functions instead of 84.
- The big program writes a 104 KB object instead of a 6.8 MB one, and its
  executable is 50 KB instead of 2.4 MB.
- One test in a file of its own costs 77 ms instead of 90 ms.
- What is left of the big debug build is the front end (369 ms) and the
  lowering of every body, reached or not. Lowering on demand is the next thing
  to take away: the emitter already settles each call on its function as it
  writes the call, and already keeps a queue for generic instances, so a work
  list that starts at `main` and grows from the calls it lowers needs no new
  name lookup and no cached interface.

## Phase 0. Pay only for what the program reaches

This phase needs no cache and no cache keys. It is a third to a half of the
win at a tenth of the risk of the phases after it, and phase 2 cannot work
without it: a package that lowers everything it imports would produce an
object file for everything, however little the program asked for.

1. Landed. Dead code never reaches the object. After the lowering finishes,
   walk the module from its roots and delete the function definitions nothing
   can reach. The roots are `main`, every definition the link needs by name,
   and every function a global initializer or an address-of names. This cannot
   delete something the program uses, because the walk follows the references
   the lowering actually wrote. A pair of dead functions that call one another
   stays, as it does in LLVM's own dead-global pass, because neither of them
   ever runs out of uses.
2. One test binary. `duxc test` builds the program once, with every `#[test]`
   function kept, and runs each one from its own process, so a trap still takes
   down only its own test (M7). Today every test pays for the whole program:
   lowering, passes, object, link. The per-function `.text.*` sections and
   `--gc-sections` already keep the binary small.

   This step waits for one ruling. The shared object would hold the program and
   its test functions, and the object written per test would hold `main` and
   the verdict around one call. The call crosses an object boundary, so it has
   to carry the hidden allocator exactly as a call inside one program does
   today. Two answers, and neither is free:

   - The build writes the entry itself. The driver hands `dux_codegen` a module
     that is only "make the first context, call this external function, return
     0", so no source spelling is involved and the hidden parameter is the
     emitter's own business.
   - The language says it. A `#[c_name]` extern is C's ABI, which passes no
     allocator, so a Dux-ABI spelling (an attribute on the extern, or
     `extern "dux"`) is what the harness would write. That is surface syntax,
     so it is the owner's call.

   A third path needs no ruling and no new call: keep the whole program in one
   object *and* one process per test, and make the repeated work cheap by
   caching (phase 3). That is the fallback if both answers above are refused.
3. Parse the files on more than one thread. Files are independent up to the
   merge, and `SourceMap` hands out `FileId`s before the parse. The merge order
   fixes the order diagnostics arrive in, so a parallel parse must collect per
   file and join in the order the files were walked.

## Phase 1. Remember the front end

The front end is the part the editor pays for on every keystroke, so this is
the phase the LSP waits for.

1. Give each file a content hash, and each package the hash of its own files.
   Store the fingerprints in `.dux-cache/<compiler version>/`.
2. Write a package interface out beside the object file: the exported
   signatures, the record layouts, the trait implementations, and the
   diagnostics the package produced. This needs a small serialization format
   of its own (a `dux_meta` crate), versioned with the compiler.
3. Stop merging every package into one flat `Program`. A package must be
   resolved and typed against the interfaces of the packages it imports. This
   is the bulk of the phase: `dux_hir` reads a whole program today, and D53
   removed the import graph on purpose. The graph comes back as data.
4. Re-check a package only when its own files change, or an interface it
   imports changes. Replay the stored diagnostics for every package that did
   not change, in the same order `dux_diag::order` gives today.

## Phase 2. One object file per package

1. Lower each package into its own LLVM module, and write one object file for
   each. The link takes the list of objects.
2. Give the shared definitions linkage the linker can merge. Today
   `dux.List.string.push` and the type metadata are ordinary strong global
   symbols, so two packages that instantiate the same type would collide. They
   need `linkonce_odr` or weak linkage with a COMDAT group. This is the largest
   single change in the plan.
3. Choose one owner for the things a program may hold only once: each
   `global`, the runtime helpers the debug allocator and the leak report need,
   and the print helpers. The owner is either the package that declares them or
   one `dux_rt` object built by the driver.
4. Hand the compiled C bitcode to the link as its own object, and keep the
   declarations the importing package needs. Today the bitcode is linked into
   the module before the lowering starts (`Options::bitcode`).
5. Link, always. A link costs a few milliseconds, and keeping that step simple
   keeps everything above it simple.

## Phase 3. Decide what to rebuild

1. The key for a package is the hash of its own files, the keys of the packages
   it imports transitively, and every input that changes generated code: the
   optimization level, `-bounds-check=on|off|auto`, the debug allocator, the
   target triple, the hashes of the C inputs, the text of the standard library,
   and the compiler version.
2. Rebuild a package when its key changes, and reuse its object file when it
   does not. Report the errors of an unchanged package from its stored
   diagnostics.
3. Give the LSP the same interfaces. Keep the parsed and checked packages in
   memory, keyed by the content of the buffer, and re-check only the edited
   package and the packages that import it.

## Rules the cache must keep

These come from how the language and the test suite work today. A cache that
breaks one of them breaks a promise, not just a build.

- The corpus pins stdout and stderr for every fixture. A rebuild of an
  unchanged program must print the same diagnostics in the same order, so the
  cache stores rendered diagnostics and renders them from the stored text.
- D53 keeps the diagnostics of an unimported package until something imports
  it. The cache stores those held-back diagnostics too.
- The debug allocator and the bounds checks change generated code for the
  standard library. They must be part of the key, or a `--release` flip reuses
  an instrumented object.
- The debug runtime belongs to the host (`--target` needs `--release`). The key
  holds the triple, so a cross build can never read a host object.
- The cache directory belongs to one compiler version. A build after an upgrade
  starts clean rather than trusting an object another `duxc` wrote.
- Nothing may depend on the order two packages are built in, so phase 2 and
  phase 3 can build packages on more than one thread.

## Measuring

Keep these numbers in this file as each phase lands, on the same box and the
same two programs. The two things that matter are the debug build of a big
program after a one-line change, and the time `duxc test` pays per test.
