# Parse the files on more than one thread

State: open. Decision: D56. Code: `Build::gather` in
`crates/dux_driver/src/lib.rs`.

## What it does

`Build::gather` walks the build's roots and reads, lexes and parses every
`.dux` file it finds, one after another. The files are independent up to the
merge: `SourceMap` hands out a `FileId` before a file is parsed, and nothing in
a parse looks at another file. Parsing is therefore the first work in the
compiler that can be spread over threads with no new structure.

## The rule it must keep

Diagnostics are collected per file, and the order a program reports them in is
pinned by the corpus. A parallel parse must collect into the slot the file was
walked into and join in walk order, so the report cannot depend on which thread
finished first.

## Steps

1. Read every file's text first, so the walk order and the `FileId`s are fixed
   before any thread starts.
2. Parse on a thread pool, `rayon` over the indexed list, each parse returning
   its own `Program` and its own diagnostics.
3. Merge in index order, exactly as the loop does today.

## How it is called done

- A test that a directory whose files carry errors reports them in the same
  order the single-threaded loop reported them. The driver test suite already
  holds fixtures with errors in more than one file; the pin is that nothing
  about their expected text changes.
- Numbers for `check`, which is all front end.
