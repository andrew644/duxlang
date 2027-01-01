# Lower on demand

State: landed. Decision: D56, first rule, seen from the other side: what a
program never reaches is not built, and it is cheaper still never to write it.
Code: `crates/dux_codegen/src/lower.rs`.

## What it does

The lowering used to declare and then lower every function and method of every
imported package. It now starts at the roots and grows: a body is lowered when
a call, an address taken or a root names it, on a work list, exactly as generic
instances already worked (`self.pending` is that work list, one instance per
call that asks for one).

No new name lookup was needed. The emitter already settles each call on its
function before it writes the call, because it needs that function's signature.
That is the moment the callee joins the work list:

- A root starts the list. A root is a name this module holds for a caller
  outside it: `main` when the module is the program's entry, and everything in
  `Options::keep` and `Options::harness`. `keep` grew from "do not delete this
  later" into "this module is built for this name".
- A body joins the list when another body writes a call to it: a call by name, a
  method call, a method reached through a trait `impl`, a conversion, a function
  addressed with `&` so a `fn` value carries what it names, and a deferred call.
  The alias a trait method answers to by its plain name leads to the same body.
- A name the program does not declare is a C function or an instantiation of a
  generic, and neither has a body to write here.
- The two lists, bodies to write and instances to write, are drained together,
  so a generic body that calls an ordinary function and an ordinary body that
  asks for an instance are both followed as far as they go.

The pass over `units` that lowered every body is gone, and so is the limit
noted in `strip-unreached.md`: two dead functions that call one another no
longer survive, because neither is ever written.
`tests/e2e/a_cycle_no_call_reaches_never_reaches_the_object` keeps that true.

## What a program no longer hears about

What a program never reaches is never built, so the build no longer complains
about a body nothing calls. A lowering complaint (a gap reported as `E0007`, or
`not all paths return a value`) inside a body that is never lowered goes unsaid.

`not all paths return a value` was the one complaint the corpus pinned, and
`duxc check` never reported it: only the build did, for every function, called
or not. Two fixtures now name a function the program actually calls, and
`a_body_nothing_reaches_makes_no_complaint` pins the new silence.

Two things follow that the owner may want to settle separately:

- An error in code a program never runs belongs to the checker, and the checker
  does not look for it today. Under D56 the build is no longer where it shows.
- `--emit=obj` of a package with no `main` and nothing kept writes an object
  holding nothing, because nothing was asked for. `Options::keep` answers it,
  and [one-object-per-package.md](one-object-per-package.md) is where a package
  says what it holds for others.

## What stayed

- Allocation analysis runs before the lowering and decides the hidden allocator
  parameter of every function. It still reads the whole program. Narrowing it to
  the reached set would make a parameter list depend on which bodies happened to
  be lowered, and a caller in another object could not agree with it. Reading
  the whole program fast turned out to be the available win, and
  [allocation-scan.md](allocation-scan.md) is that.
- The lowering still names every function the program declares before it writes
  any body, so calls have something to settle on. `strip.rs` now sweeps the
  promises nobody meant anything by, which is what an unreached body leaves
  behind.

## Numbers

The dev box, a `duxc` built in debug mode, best of three, on a program of 3,002
functions where three are reached:

| What | before | after |
|---|---|---|
| one debug build | 5.05 s | 2.05 s |
| twenty tests of that program | 5.48 s | 2.53 s |
| `hello` debug build | 37 ms | 35 ms |

`hello` does not move: it reaches nearly everything it declares, so the walk
grew at about the speed the old pass ran at. What is left of the big build is
not lowering. The front end takes 76 ms; the rest is promising 3,002 functions
with their signatures, folding in the C bitcode, and writing the object. The
next two steps are about exactly that.
