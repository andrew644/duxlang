# One program, one entry per test

State: in progress, sub-steps 1 and 2 of 5 landed. Decision: D57.
Code: `crates/dux_codegen` (the names to keep, and the entry) and
`crates/dux_driver/src/lib.rs` (`run_tests`, `link`).

## What it does

`duxc test` compiles the program once into one object that holds every
`#[test]` function and, beside them, one harness function per test — `main`'s
work, written by the build under another name. Then, per test, it writes one
small object whose whole content is the call that reaches that test's harness
function, links the two, and runs the result in a process of its own. A trap
still takes down only its own test (M7), and the leak report still belongs to
one test. What every test used to pay for the whole program, lowering, passes
and object emission, the run pays once.

## Why the build writes both sides

The entry calls a function that lives in another object. Any call across that
boundary has to agree with the object it calls into, and a Dux call may carry a
hidden allocator parameter (D10) that follows from what the allocation analysis
said about the definition (`lower.rs`: `hidden_context = !external &&
allocating.contains(key)`). A declaration written by hand would have to repeat
that decision. Get it wrong by one parameter and the two objects disagree about
a call, the link says nothing, and the heap finds out later. D57 therefore
refuses a spelling for it and gives the job to the emitter, which writes both
sides of the boundary and decides the hidden parameter once, as it does for
every definition it lowers.

## The sub-steps

Each one is committed alone, green.

1. Landed. `Options` gained `keep`, the names the stripping walk treats as
   roots beside `main`, and `strip.rs` takes it. No behaviour change yet: the
   driver passes an empty list. Proof:
   `a_name_the_build_asks_to_keep_survives_the_walk` and
   `a_name_the_build_does_not_ask_for_still_vanishes`, in
   `crates/dux_codegen/tests/ir.rs`.
2. Landed. `CompiledModule::build_without_entry` builds a module that carries
   no `main`. It skips the `main` checks, and the program's own `fn main()` is
   lowered as an ordinary function under `dux.main`, so the `main` the link
   calls has no rival. A `main` nothing kept calls is not written at all. What
   this module lacks is only the name `main`: the harness functions of step 3
   do a root's work inside it. Nothing uses it yet. Proof: four unit tests in
   `crates/dux_codegen/tests/ir.rs`,
   `a_module_built_without_its_entry_holds_what_it_was_asked_to_keep`,
   `a_module_built_without_its_entry_needs_no_main_of_its_own`,
   `a_main_a_kept_function_calls_is_an_ordinary_function_under_its_own_name`
   and `a_main_no_kept_function_calls_leaves_the_module_entirely`.
3. The shared object gains one harness function per test, and the per-test
   object gains nothing but the call.

   The harness function is `main` under another name: it is lowered the way
   `main` is lowered today, so it binds the root context, arms the leak report,
   calls its test, turns an `Err` answer into the verdict trap and returns 0.
   The entry is the one call that reaches it, and nothing else.

   The order is not a detail. The debug allocator's bookkeeping, the leak
   report and the root context all live where the allocations happen, which is
   the shared object: an `atexit` armed in a second object would report the
   allocations of a program that made none there. Putting `main`'s work in the
   object that holds the runtime leaves one call crossing the boundary, and
   that call takes no parameters at all — not even the hidden allocator. The
   two objects cannot then disagree about anything, which is the failure D57
   was written to keep out.

   Proof: unit tests on the textual IR, one for a test that allocates and one
   that does not, that the harness function is a root like `main` (no hidden
   parameter, root context, leak report armed), that an `Err` answer traps, and
   that the entry object holds one call and a `ret i32 0`.

4. `link` takes a list of objects instead of one, and `run_tests` builds the
   shared object once and one entry per test. The old `test_harness` program
   builder and `build_verdict` go away with this step. Proof: the whole test
   corpus, which already covers a passing test, a failing test, a leaky test,
   a test found at any depth, and a test that stops by signal.
5. Numbers into this file, and the state line in `README.md`.

## What it must not cost

- A test's process must still be its own. No dispatch inside one binary, which
  would need a program to read its own command line. The language does not
  offer that today, and this step is not the reason to add it.
- Per-test object and executable names stay as they are, so a failing test
  still points at the same file it points at today.
- The verdict for a test that answers with a `Result` must trap exactly as
  `assert_always(false)` traps, because the corpus pins that exit.
- A test that calls the program's own `main` calls that `main`, the one the
  program wrote, and never the entry the build wrote. The old harness replaced
  `main` with the test call, so such a test called itself; the shared object
  keeps the two apart by name.
