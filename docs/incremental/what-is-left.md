# What is left, and how big each piece is

Status: this is the account of the plan's remaining work, written after Phase 0
was finished and Phase 1 was half finished. It exists so that the next person
does not have to rediscover which walls are architecture and which are plumbing.

Everything measured here was measured with two binaries of this repository run
back to back on the same machine in the same minute — the machine drifts by ten
percent over an hour, so numbers from different sittings do not compare.

## Where the plan stands

| Phase | Where it is |
|---|---|
| 0 — never build what the program does not reach | **done** |
| 1 — interfaces, one package at a time | **half**: the front end remembers what it said about an unchanged program; a changed one is still read whole |
| 2 — one object per package | not started; it needs Phase 1 |
| 3 — the key | **started**: one key for the whole program, and the memory built on it |

Phase 0 is worth naming plainly, because its size was guessed wrong at the start:
the plan opened by assuming most of the 4.4 seconds was LLVM. It was not. Of what
a big build does now, the front end is about half, the back end's *declaration*
work is about a fifth, and the machine code — LLVM's IR, its passes and the object
file — is about a tenth. The rest is the program's own text, the linker and
starting the process, none of which Phase 0 could touch.

## What is left

### 1. One package read against interfaces, not against programs

This is the real remaining architecture work, and it is a design, not a
reorganisation. The pieces that have to be decided, in the order they block each
other:

**The interface itself.** What one package hands the next: the names it exports,
what they are (`fn`, `const`, `struct`, `trait`, …), their types, the shape of
generic things as they were written. A first version that carries only names and
kinds was rejected in the notes for good reason — `local.a` reaching `other.b`
needs `other.b`'s *type*, and if the type is missing the second package is read
again, which is the work the plan set out to avoid. So the interface carries
types and record layouts, which means it must be fingerprinted for the cache key,
which means it needs a canonical spelling that does not change when a comment
does.

**Where the arrival rules go.** Today one package's declarations are *merged*
into the program: the prelude is spliced into each file's text as it is read
(`dux_driver::prelude`), and an import makes the imported package's declarations
part of the importing program's name table (`Build::read` hands its declarations
to `load_packages`, which splices them in). Per-package work means each package
is read once, on its own, against the interfaces of what it imports — so the
splicing has to stop, and the name lookup that today consults the merged program
has to consult an interface instead. The prelude is already spliced before any of
that, so a package is self-contained today; that part helps.

**What `private` means to an interface.** The rule — a name written `private` is
the declaring package's alone — is enforced today by the front end's name tables,
which see everything. An interface must say which of a package's names are public
and simply not carry the rest, and the error for using one must keep the span of
the *use*, which it does today.

**Generics.** A generic `fn` and a generic `impl` are read whole today; their
instantiations are keyed by type arguments in the back end, globally. Split per
package, an instantiation has no obvious home package, which is exactly the
question Phase 2 must answer for object files. The plan's answer — COMDAT /
`linkonce_odr`, so the linker keeps one of several identical definitions — is
probably right, and it should be settled before the interface format is frozen,
because it decides whether an interface must carry instantiation keys.

**Why nothing else is blocked by D53.** D53 says what a package *is* (a name, and
a file it writes), how an import reads it (merged into the scope of the names it
exports), and what `private` refuses. None of that says which stage is handed
what. D56's rules 3 and 4 already describe per-package work. Do not go looking
for a decision that forbids this; there is none.

### 2. The type checker's order

`dux_hir::check` is the largest single thing a big build does — 48 ms of a cold
check's 135, of which 11 ms is collecting the signature of every function and
35 ms is reading every body. It is not one pass but five, and the last one ends in a queue: a `fn` whose
parameters were left unwritten waits until some use answers them, and the answer
may arrive in the body of another such function. So the order it works in is part
of what it computes. Spreading it over cores, or reading packages in parallel,
needs inference that can be settled out of order. That is a design decision with
its own D-number ahead of it.

### 3. Per-package keys and per-package objects (Phases 2 and 3)

One object per package, each with its own key, needs four things that do not
exist yet: the interface to key on (item 1); a rule for who emits each *global*
(exactly one owner, since two objects each holding `dux.rt.used_alloc` collide);
a rule for who emits the runtime — today it lives in the object that holds
`main`, and with one object per package the roots per object change; and the
strip step re-expressed per object, where a root in one object is a symbol the
linker will find in another.

### 4. The eager work that is left

The flattening that was 32 ms of copying is gone
([flat-in-place.md](flat-in-place.md)); what is left of that kind is measured,
not guessed:

- **`declare` promises every function its signature** — 35 ms of a big build, for
  9,227 functions where 150 are reached. Measured inside it: 9 ms working out
  parameter types, 10 ms asking LLVM for the function, the remainder symbol names
  and symbol-table lookups. The catch is that `declare` also reports two functions
  sharing a name, and it reports it for functions nothing reaches. Making the
  promise lazy must keep that report eager and in the same place — the codegen
  report is sorted by span at the end, which is what makes laziness able to be
  silent about order — and must decide, with a design note, whether an
  unsupported parameter type in a function nothing reaches is still an error. It
  is one today, and D56's first rule argues it should not be.
- **`collect_functions` gives every function its signature in the type checker** —
  11 ms of the checker's 48, for functions most of which no call names. The same
  lazy shape fits, but the resolution helpers read "the module I am reading now"
  off the checker rather than through an argument, so the home has to become a
  parameter before the work can be spread or skipped.
- **the allocator walk's own name tables** — about 12 ms of its 17, the tables it
  builds around the bodies it scans. The bodies are walked on every core; the
  tables are not, and could be, the same way the declarations are: build the
  pieces in parallel, merge them in declaration order.

## What the plan's numbers should be aimed at

For the 150-package program, a build that changed one line still costs the whole
front end. Item by item, what is left in a cold `check`:

| What | ms | Can it be skipped when a package did not change? |
|---|---|---|
| start the process | 7 | no |
| read and hash every walked file | 17 | no (reading is not the cost) |
| parse every file | 31 | yes, per package, if parsed trees were kept |
| collect the names the program declares | 13 | yes, per package |
| read every declaration against those names | 12 | yes, per package |
| type check every body | 48 | yes, per package, after item 2 |

So a one-line change, with Phase 1 finished, is reading + hashing + the changed
package's own front end: something like 50 ms instead of 135, and the same idea
then applies to the back end in Phase 2. `hello.dux` will not move much: it is
45 ms, of which 7 is starting the process and 18 is `clang` being asked to link
one object — see
[the floor under every build](README.md#what-a-build-cannot-avoid).
