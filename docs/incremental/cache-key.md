# Decide what to rebuild

State: open. Phase 3. Decision: D56, fourth rule: the key of a package holds
every input that reaches machine code. Code: the driver, beside
`build_c_bitcode`, which already keys C translation units this way.

## The key

A package is rebuilt when its key changes, and its object file is reused when it
does not. The key holds:

- the content hash of the package's own files;
- the keys of the packages it imports, transitively;
- the optimization level;
- `-bounds-check=on|off|auto`, and the debug allocator, which follow it;
- the target triple;
- the hashes of the C inputs, which the existing C cache already computes;
- the text of the standard library, which travels inside the compiler;
- the compiler version.

The directory is `.dux-cache/<compiler version>/`, so a build after an upgrade
starts clean rather than trusting an object another `duxc` wrote.

## Steps

1. Write and read a manifest of keys in the cache directory. Nothing is reused
   yet, so a wrong key costs nothing.
2. Reuse an object file when its key matches, and report an unchanged package's
   errors from its stored diagnostics.
3. Give the LSP the same interfaces. Keep the parsed and checked packages in
   memory, keyed by the content of the buffer, and re-check only the edited
   package and the packages that import it.

## How it is called done

- A one-line change to one package of a big program rebuilds in a fraction of
  the clean build, and prints the same diagnostics.
- Flipping `--release`, `-bounds-check` or `--target` rebuilds everything,
  because each is in the key. Pin all three.
- Deleting `.dux-cache` changes nothing a program can see.
- A build with a cache the compiler did not write is refused, not trusted. The
  manifest says which `duxc` wrote it.
- Numbers: the debug build of the big program after a one-line change, and the
  time `duxc test` pays per test.
