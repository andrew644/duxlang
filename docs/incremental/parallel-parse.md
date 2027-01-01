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

## The same trick over the declarations

Parsing was only the first half of the front end that can be done on more than
one thread. `dux_hir` then reads every declaration of the program — its names,
its defaults, the names its bodies reach — and that took another 34 ms of a
169 ms `check`, on one thread.

What made it safe is the same shape as the parse: a declaration's names come
from what the program *declared*, which is all collected before any body is
read. So the resolver is split in two:

- `Names` holds what the program declares — every name, where each was first
  written, the signature behind each callable, and what each file reached for.
  It is built in declaration order, and it is where a name that steps on
  another's name is said so.
- `Resolver` reads one declaration against those names. It owns the scope stack,
  the complaints and the package words it settled, and nothing about one read is
  of interest to another.

`Names::read_bodies` hands every declaration to `par_iter` and joins what they
said back **in the order the program wrote them**, which is the order one pair
of hands would have said them in. The corpus did not change a byte. The two
phases keep their own order too: what the names of a program are is settled
before what its bodies say, and `a_name_stepped_on_is_said_before_the_bodies_are_read`
holds that.

What is *not* parallel yet is `dux_hir::check`, 48 ms. It is not one pass over
the declarations but five — conversions, then `const` and `global` types (which
later declarations read), then field defaults, then every inherent `impl`
method's signature (which bodies call through), then the bodies — and the bodies
end in a queue: a `fn` whose parameters were left unwritten waits until some use
answers them, and that use may be another waiting function. So the order the
checker works in is part of what it computes, not just of what it reports, and
spreading it needs the inference turned into something that can be settled out of
order. That is a design, not a reorganisation.

## Numbers, again

| | before | after |
|---|---|---|
| `check`, 150 packages, nothing remembered | 196 ms | 167 ms |
| `build`, the same program | 348 ms | 316 ms |
| `build`, nothing changed since it was built | 194 ms | 165 ms |
| twenty tests of it, all kept | 226 ms | 189 ms |

One-thread `check` of the same program is 256 ms, so the front end now runs
nine-tenths faster on eight cores than it does on one. A small program is where
it always was: `hello.dux` does not have enough declarations to be worth
dividing up.
