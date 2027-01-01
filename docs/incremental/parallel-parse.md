# Parse the files on more than one thread

State: landed. Decision: D56. Code: `Build::gather` in
`crates/dux_driver/src/lib.rs`.

## What it does

`Build::gather` walks the build's roots and reads, lexes and parses every
`.dux` file it finds. The files are independent up to the merge: `SourceMap`
hands out a `FileId` before a file is parsed, and nothing in a parse looks at
another file. Parsing was therefore the first work in the compiler that could be
spread over threads with no new structure.

## The rule it must keep

Diagnostics are collected per file, and the order a program reports them in is
pinned by the corpus. A parallel parse must collect into the slot the file was
walked into and join in walk order, so the report cannot depend on which thread
finished first.

## What changed

1. `gather` reads and numbers every file first, in walk order, so a file's
   `FileId` and its place in the report are settled before a thread starts. A
   file that cannot be read is reported there, where it always was.
2. Each waiting file is then parsed on a `rayon` pool, over the indexed list. A
   parse takes `&SourceMap` and returns its own `Program` and its own
   diagnostics; `parse_file` no longer needs the map for writing.
3. The merge runs in index order and is unchanged: the package a file wrote,
   whether the file is under the build's own directory or under a `--deps` root,
   and whether what the file said is said now or held until something imports
   it (D53), all still happen one file at a time in the order the walk found
   them.

The standard library files a build reaches only when something imports them are
still parsed on demand, one at a time, in `Build::read`.

## How it was called done

- `files_that_all_complain_are_reported_in_walk_order`, in
  `crates/dux_driver/tests/reading.rs`: three files written to the directory out
  of order, each complaining over a word of its own, and the report names the
  words in walk order.
- The whole corpus, whose fixtures hold more than one file and pin the exact
  text and order of what they report. Nothing about that expected text changed.

## Numbers

The dev box, eight cores, a `duxc` built in debug mode, best of three, on a
program of 150 packages, 9,000 functions and 54,605 lines:

| What | before | after |
|---|---|---|
| `check` | 247 ms | 169 ms |
| `build` | 819 ms | 774 ms |

`check` is all front end, so it takes most of the benefit. `build` is dominated
by what the back end still does for every package it imports, which
[interfaces.md](interfaces.md) and
[one-object-per-package.md](one-object-per-package.md) are about.
