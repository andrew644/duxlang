# An imported package travels; it is not copied

State: landed. Phase 0 in spirit — no cache, no key, one line of policy.

## What it does

`Build::read` answers the question "what does this import name?". It used to
answer it with `package.clone()`: every declaration of the package, every body,
every type, deep-copied out of the map the build keeps.

A build reaches a package once — the arrivals map in `load_packages` is what
says so — and everything the rest of the build asks that package for afterwards
is which files it holds and what those files said, both of which stay behind.
So the declarations now move instead of being copied: `read` takes the
declarations out of the map and hands the map's copy back emptied, and the
program is built out of the piece that travelled.

The cost went with the number of packages a program imports, which is the shape
of a cost you do not notice until somebody writes a program with a hundred and
fifty of them: 20 ms of a 167 ms `check`.

## What it is not

It is not the standard library. The one standard library package this program
reaches takes 2 ms to parse, and `Build::read` parses the packages it carries on
demand exactly as it always did — those live inside the binary as text, and there
is nothing to take.

## How it is called done

A package reached by two files is still read once, and both files still see its
names. `tests/e2e/a_package_bound_to_another_word` is that program: `main`
imports `game` and `ledger`, `game` imports `ledger` under another word, and the
pinned stdout needs `ledger.total()` to answer in both of them. The whole corpus
passes unchanged, which is the same statement about every other shape of import.

## Numbers

| | before | after |
|---|---|---|
| `check`, 150 packages, nothing remembered | 167 ms | 147 ms |
| `build`, the same program | 316 ms | 301 ms |
| `build`, nothing changed since it was built | 165 ms | 145 ms |
| twenty tests of it, all kept | 189 ms | 170 ms |

`hello.dux` does not have enough packages to feel it, and did not move.
