# Strip what nothing reaches

State: landed. Decision: D56, first rule. Code:
`crates/dux_codegen/src/strip.rs`, called from `CompiledModule::build_with_line_tables`
between the lowering and the pass manager.

## What it does

The lowering writes every body it was given. The walk afterwards takes the
module apart from its roots and deletes the definitions nothing can reach, so
the pass manager and the object file never see them.

The roots are:

- `main`, the entry the link calls.
- every name the build asks to keep, and every entry the build wrote for
  itself (`Options.keep` and `Options.harness`; `test-entry.md` says why).
- every function a global initializer names, which covers a table of function
  pointers and the C bitcode's own constructors.
- every function an instruction names, which covers a call and an address
  taken.

A definition is deleted only when it runs out of uses, so nothing the program
refers to can vanish: the walk follows the references the lowering really
wrote.

## Known limit

A pair of dead functions that call one another stays. Neither ever runs out of
uses, and deleting one would leave the other holding a reference to nothing.
LLVM's own dead-global pass has the same limit. Removing it means deleting in
post-order over the dead part of the call graph, which `lower-on-demand.md`
makes unnecessary: those bodies would never be lowered at all.

## How it is called done

- `a_function_no_call_reaches_is_never_written_into_the_module` and
  `a_function_a_value_names_is_as_reached_as_a_function_a_call_names`, in
  `crates/dux_codegen/tests/ir.rs`.
- The fixture `a_function_no_call_reaches_never_reaches_the_object` runs, and
  `what_no_call_reaches_never_reaches_the_object` reads its object file with
  `nm` and finds the called function and not the other one.

## Numbers

| | before | after |
|---|---|---|
| `hello` object | 84 functions | 4 functions |
| `hello` `build` | 51 ms | 45 ms |
| `hello` `build --release` | 69 ms | 48 ms |
| big program `build` | 2.36 s | 1.90 s |
| big program `build --release` | 4.22 s | 1.95 s |
| big program object | 6.8 MB | 104 KB |
| big program executable | 2.4 MB | 50 KB |
| one test, alone in a file | 90 ms | 77 ms |
