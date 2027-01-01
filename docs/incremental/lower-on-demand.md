# Lower on demand

State: open. Decision: D56, first rule, seen from the other side: what a
program never reaches is not built, and it is cheaper still never to write it.
Code: `crates/dux_codegen/src/lower.rs`.

## What it does

The lowering today declares and then lowers every function and method of every
imported package. It should start at the roots and grow: a body is lowered when
a call, an address taken or a root names it, on a work list, exactly as generic
instances already work (`self.pending` is that work list, one instance per call
that asks for one).

No new name lookup is needed. The emitter already settles each call on its
function before it writes the call, because it needs that function's signature.
That is the moment to add the callee to the work list. The same holds for an
address taken, a conversion, a method reached through a trait, and the alias a
trait method gets from its owner.

## What goes away with it

- The pass over `units` that lowers every body.
- The limit noted in `strip-unreached.md`: two dead functions that call one
  another no longer survive, because neither is ever written. The walk in
  `strip.rs` stays for the C bitcode the linker folds in, which this pass never
  sees.

## Two things to be careful about

- Diagnostics. A lowering complaint (a gap reported as `E0007`) inside a body
  that is never lowered would go unsaid. The fixtures that expect such an error
  must name a function the program reaches, or the step must report the gap
  when the declaration is declared rather than lowered.
- Allocation analysis runs before the lowering and decides the hidden allocator
  parameter. It reads the whole program, so it stays as it is. It must not be
  narrowed to the reached set, or a parameter list would depend on which
  bodies happened to be lowered.

## How it is called done

- A unit test that a body nothing reaches leaves no trace in the IR, beside the
  existing test that a reached body does appear.
- The whole corpus in both builds, because this changes which bodies exist.
- Numbers: the big debug build, where the lowering is the bulk of what is left.
