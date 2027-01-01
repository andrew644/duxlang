# Decide what to rebuild

State: started. Phase 3. Decision: D56, fourth rule: the key of a package holds
every input that reaches machine code. Code: `crates/dux_driver/src/key.rs`, used
by `build` and `run_tests`.

## What is landed

The key exists, is written next to what it measures, and is read back before a
build takes the work again. Today it measures a whole program rather than one
package, because the compiler still builds a whole program at a time —
[one-object-per-package.md](one-object-per-package.md) is what moves the same key
down to package size.

A build of an executable takes the measure before it lowers anything:

- the text and the name of every file it read, in the order it walked them. That
  includes the standard library, whose text travels inside the compiler and is
  read into the same map, and every package directory it was shown, whether or
  not the program imports it. The names are in it because the line tables put
  them in the object.
- the promises the build makes about the machine code: the optimisation level,
  whether the bounds are checked and whether the allocator keeps its bookkeeping
  — held as the promises that come out of `-bounds-check=auto`, not as the words
  the user chose, so a promise spelled another way is the same question. The
  target triple, the names the build asks to keep and the names it wrote entries
  for.
- the contents of every C bitcode file it will fold in, which is the header's
  own content, so a header that changed is a different question.
- what the build will hand the linker, and which linker it will hand it to. The
  key covers this because a build that reuses also skips the link, and a program
  that stopped needing `-lm` must be linked again.
- which compiler is asking: its version, and the size and last write of the file
  it is running from. A rebuilt compiler is a different answer machine even when
  its version number says nothing happened.

Keys live in `.dux-cache/<compiler version>/<name>.dux-key`, so a build after an
upgrade finds no key at all and starts clean rather than trusting an object
another `duxc` wrote. A key that cannot be read, or is not the shape this build
writes, or names another compiler, is no key: the build builds everything, which
is what every build did before there were keys.

The two builds that reuse are `duxc build` and `duxc test`. `duxc build` keeps
the object *and* the executable, and says `left prog as it was` rather than
claiming a file it did not write; it only does that once the executable is
standing, so a build that died between the object and the link is not taken for
one that finished. `duxc test` keeps the one object every test links beside, and each test's
executable along with it. What it never keeps is the running: every test is
started in a process of its own on every run, which is the part of a test run
that cannot be skipped, and a test that fails or leaks says so on the run after
the one that said it. A build asked for `--emit=llvm-ir` or `--emit=obj`
writes the module again: it asked for the thing itself.

What a build still does every time: read the files, parse them, name the
declarations, type the program and report it. That is the front end, and
[interfaces.md](interfaces.md) is what stops an unchanged package paying for it.

## What the key does not reach

The key reaches the link line and the linker's name, but not what the linker
finds at the other end: a system library that changed under a program that did
not, or an upgraded `clang`, is not a change the compiler can see. Neither is a
file the program never read. Both are rare and both have the same answer: delete
`.dux-cache`, which is the whole of what `dux clean` would do, and which
`deleting_the_cache_directory_changes_what_a_program_can_see_nothing` pins as
harmless.

## Numbers

The dev box, a `duxc` built in debug mode, best of three:

| What | cold | kept |
|---|---|---|
| one build of 150 packages, 9,227 declarations | 329 ms | 176 ms |
| twenty tests of that program | 759 ms | 212 ms |
| one build of `hello.dux` | 40 ms | 17 ms |

The test run is the best number here, because a test run was twenty-five builds
and is now one run of twenty executables. What is left of a kept build is the
front end and, for `duxc build`, the link: the files are still read, parsed,
named, typed and reported, because nothing less answers "is this program well?".
That is what [interfaces.md](interfaces.md) is for.

## What is left

1. Move the key from the program to its packages, once each package has an
   object of its own. Then a one-line change rebuilds one package rather than
   nothing at all or everything.
2. Report an unchanged program's diagnostics without reading it. This is done,
   by a different route than the one first written here: the report itself is
   kept, not a description to render again, so a replay cannot differ in a comma
   from the build it stands for. `duxc check` answers in 16 ms instead of 194
   ([interfaces.md](interfaces.md#the-first-half-done-without-touching-the-interfaces)).
   The key does not carry it: what is remembered is keyed by the text alone,
   because words do not change when the optimiser is asked to work harder.
3. Give the LSP the same answers in memory, keyed by the content of the buffer,
   so it stops running the front end from disk on every change.

## How it is called done

Landed, in `crates/duxc/tests/incremental.rs` and `crates/dux_driver/src/key.rs`:

- A build asked the same question twice leaves the answer alone, and says so.
- A program that changed, or one file of a package that changed, is answered
  again, and says what it now says.
- `--release` and `-bounds-check=off` rewrite; `-bounds-check=auto`, which is
  what a debug build promises anyway, does not.
- What the linker is handed is in the key: a program that stops needing `-lm` is
  linked again.
- A program that cannot be read still says so, over a key that would have been
  reused; and the next good build is normal.
- `--emit=obj` and `--emit=llvm-ir` still write what they asked for.
- `-o` gets its file whether the build wrote the machine code or kept it.
- Deleting the cache directory changes nothing a program can see.
- A key of another shape, or written by another compiler, is no key at all.

Left for the package-sized key:

- A one-line change to one package of a big program rebuilds in a fraction of the
  clean build. Today it rebuilds the whole program, which is a fraction of
  nothing: the clean build is the same cost.
