# One program, one entry per test

State: landed. Decision: D57.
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
3. Landed. `Options.harness` names the entries the build wrote for itself, and
   each is lowered the way `main` is: it binds the root context, arms the leak
   report, answers with 0, keeps what it calls, and takes no hidden allocator.
   `CompiledModule::build_entry_to` writes the other side, and it is one call:
   `main` calls the named harness function and hands back its answer, with no
   runtime of its own.

   The order is not a detail. The debug allocator's bookkeeping, the leak
   report and the root context all live where the allocations happen, which is
   the object that holds the program: an `atexit` armed in a second object
   would report the allocations of a program that made none there. Putting
   `main`'s work in that object leaves one call crossing the boundary, and that
   call takes no parameters at all — not even the hidden allocator. The two
   objects cannot then disagree about anything, which is the failure D57 was
   written to keep out.

   Proof: `an_entry_the_build_writes_owns_the_run_it_is_in`, which reads the
   textual IR of a harness function around a test that allocates, and
   `the_entry_the_build_writes_is_one_call_and_an_answer`. The verdict — an
   `Err` answer trapping as `assert_always(false)` traps — is the body the
   driver writes into the harness function, so it is pinned by the test corpus
   in step 4.

4. Landed. `run_tests` writes one harness function per test into the program
   it builds once — `harness_entry` for the body, `build_verdict` for the
   `Result` arms — names them in `Options.harness`, and builds the shared
   object with `build_without_entry`. Then, per test, `build_entry_to` writes
   the entry, `link` takes the two objects, and the process runs as it did.
   `test_harness` is gone. Proof: the whole test corpus — a passing test, a
   failing test, a leaky test, a test found at any depth — and
   `one_object_carries_the_program_and_one_entry_carries_each_test`, which
   reads both objects with `nm`: the program's object defines an entry per test
   and no `main`, and a test's own object defines `main`, names one entry, and
   holds no runtime of its own.
5. Landed. The numbers are below, and `README.md` says the step is done.

## Numbers

Best of three, dev box, `duxc` built in debug mode, against the compiler as it
was at the step before.

| What | before | after |
|---|---|---|
| one test, alone in a file | 13 ms | 10 ms |
| twenty tests in one file | 790 ms | 475 ms |
| twenty tests of a program of 3,000 functions | 4.56 s | 0.68 s |

The program of 3,000 functions is 50 packages of 60 functions each, and each
test calls one function. The whole run now writes 588 KB of scratch instead of
twenty objects for the whole program: one object of 8.3 KB for the program, and
one of 912 bytes per test.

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
