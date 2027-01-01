# Promise lazily: declare says the name, the function waits

State: landed. Decision: D56's first rule, seen from the back end's front door
— what no call names is not only never written, it is never even promised.
Code: `crates/dux_codegen/src/lower.rs`.

## What it does

The lowering declares every function the program writes before it lowers any
body: a call needs something to settle on, and a duplicate name needs saying.
Until now that declaration was the function itself — `module.add_function` for
every one of the program's nine thousand declarations, its LLVM shape built
from its parameter types, and its signature copied into a table, for the
hundred and fifty the program actually reaches.

`declare` now keeps a *promise*: the symbol the module would call the function
by, and the `Signature` its parameters and result said it has. The LLVM
function — the shape work (`fn_type`, the `sret` slot for a C record) and the
slot in the module's symbol table — appears the first time something asks:

- a call settles on it (`call_named`, a method call, a trait method, a
  conversion step, a deferred call, an operator);
- an address is taken (`&name` into a `fn` value);
- a body is about to be written, because a root or a call reached it.

`declares(key)` answers the question every lookup used to ask the function
table — *does the program declare this as a function?* — from the promise
table alone, so existence checks stay one hash.

A trait method's plain spelling (`Vec3.show`) and its trait spelling
(`Vec3.Show.show`) are one function. The second spelling is now a redirect —
one word naming where the first is kept — rather than a second copy of a
`FunctionValue`; the promise materializes under the trait spelling and records
the answer under both names.

## What stays eager, and why

`declare` still runs over every unit, and still:

- reports two declarations sharing a name, reached or not;
- refuses an unsupported parameter or result type, reached or not.

`what-is-left.md` asked whether an unsupported parameter in a function nothing
reaches is still an error. It stays one. The measurements taken while writing
this step say the question was not worth answering first: the eager half of
`declare` is the parameter types, the return type and the duplicate check, and
that is now the *cheap* half. What laziness removed was the LLVM shaping —
a measuring pass said the `fn_type` work alone was 10 ms of it — and the
bookkeeping, three table entries per name which are now one. Silencing unreachable bodies' complaints would have bought
nothing beyond what D56 already gives at the checker's door, so the report is
unchanged: same errors, same order, sorted by span at the end.

The allocation analysis still reads the whole program, for the reason
[lower-on-demand.md](lower-on-demand.md) gives: a parameter list cannot depend
on which bodies happened to be lowered.

## What a program no longer hears about

Nothing. That was the test: the whole corpus, every fixture's stdout, every
codegen IR assertion, unchanged. `strip.rs` still sweeps declarations nothing
references, and now it almost never finds one — the declarations it used to
delete were this step's promises that never came due.

## Numbers

Two binaries of this repository, run back to back in the same minute, debug
builds, `hyperfine` medians of twelve runs:

| What | before | after |
|---|---|---|
| big build — 150 packages, 9,227 declarations | 245.8 ms | **229.9 ms** |
| twenty tests of that program | 684.6 ms | 667.2 ms |
| build of 3,002 functions, three reached | 115.3 ms | 110.1 ms |
| `hello.dux` build | 44.8 ms | 44.2 ms |

Measured inside the compiler on the big program: the pass that promises every
function went 34 ms → 21 ms; the whole lowering 75 ms → 62 ms. On the fat one,
8.1 ms → 4.4 ms. `hello` does not move: it reaches nearly everything it
declares, so it pays for what it always paid for.

What is left of `declare` is the parameter types, the return types and one
table entry per name — the part that stays eager on purpose. The fat program's
object holds three exported functions, which is the whole idea, measured.
