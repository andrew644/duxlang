# One object file per package

State: open. Phase 2. Decision: D56. Code: `crates/dux_codegen`, `crates/dux_driver`.

## What it does

Each package is lowered into its own LLVM module and written as its own object
file, and the link takes the list. A change in one package then costs the
lowering of that package alone, which is what makes the reuse in
[cache-key.md](cache-key.md) worth anything. `test-entry.md` is this step in
miniature, and it is landed first for that reason.

## Steps

1. Give the definitions two packages may both produce linkage the linker can
   merge. A monomorph instance such as `dux.List.string.push`, and the type
   metadata beside it, are ordinary strong global symbols today, so two objects
   that instantiate one type collide. They need `linkonce_odr`, or weak linkage
   in a COMDAT group. This is the largest single change in the phase.
2. Choose one owner for what a program may hold only once: each `global`, the
   runtime helpers the debug allocator and the leak report need, and the print
   helpers. The owner is the package that declares them, or one `dux_rt` object
   the driver builds.
3. Hand the compiled C bitcode to the link as its own object, and keep only the
   declarations the importing package needs. Today the bitcode is folded into
   the module before the lowering starts (`Options::bitcode`).
4. Lower one package per module, one object per package, and link the list.
   The driver keeps the module of the entry package, which is where `main`
   lives.
5. Link every time. A link costs a few milliseconds, and keeping that step
   simple keeps everything above it simple.

## How it is called done

- Two packages that instantiate the same type build and link, and the program
  runs. Pin it with a fixture whose entry package and a second package both use
  `List<i32>`.
- `--emit=obj` for a package, twice in a row, writes the same bytes.
- The whole corpus, both builds, and the cross build to Windows, which is the
   case where one object per package changes the link line the most.
- Numbers: a one-line change to one package of the big program.
