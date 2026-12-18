# dux

A small systems language for games and game engines: no garbage collector, no
runtime, no borrow checker. Explicit ownership with an Odin-style implicit
`context` carrying the allocator, generics that ask what they need of a type
(`T: Ord`, or `impl Ord` where the value stands), C interop through libclang,
and machine code through LLVM. The design is `DESIGN.md`; what the compiler does
today is `docs/status.md`; the standard library's rules are `docs/stdlib.md`;
`docs/traits.md` is how the traits are built.

## Building

The toolchain is Rust (workspace under `crates/`) and LLVM 23.1 — the exact
versions `ADMIN.md` asks the machine to carry.

```
cargo build
./target/debug/duxc run hello.dux
```

## The driver

```
duxc <COMMAND> [FILE] [OPTIONS] [-- PROGRAM ARGS]

  version           print the compiler version
  check <file>      lex, parse, resolve and type check; no code generation
  build <file>      compile and link an executable
  run <file>        compile, link and execute — the program keeps this
                    process's stdin, so `< input.txt` reaches `fs.read_stdin`
  test [paths]      compile and run each #[test] function alone
  fmt [paths]       rewrite .dux files in their canonical form
  cimports <file>   report what the C importer saw, and what it left out
  lsp               serve an editor over stdin and stdout

  --release         optimise (default<O2>) instead of -O0
  --target=<triple> cross build (the debug allocator is this machine's, so
                    cross builds go --release)
  --emit=ir|ast|obj   what to print or keep instead of linking
```

## The standard library

Written in Dux, and copied into the `duxc` binary at build time — a compiler
always carries the standard library it was built with. A program sees it by
name — `import std.strings`, and `strings.split(..)` from there:

| package | carries |
|---|---|
| `std.prelude` | read without importing: `Option`/`Result` methods, `List<T>`, `HashMap<K, V>` |
| `std.strings` | order, scanning, byte classes, trims, an in-place rune walk, `Buffer`, `split`/`join`/`replace`, the parse family through `parse_radix` and `numbers` |
| `std.fs` | reads that keep a file's NULs, `read_lines`/`read_stdin` through one owned `Lines`, `size`, `append`, and path text as pure text |
| `std.sort` | a stable bottom-up merge, in place through the view, with an ascending shortcut |
| `std.search` | whether-and-where over anything, and `binary_search`/`lower_bound` over sorted runs |
| `std.algo` | `each`, `sum`, `map`, `keep_if`, `reduce`, `reverse`, `rotate_left`, `dedup`, `rows` |
| `std.math` | `sqrt`, `isqrt` exact where `sqrt(v as f64)` is not, the ring (`wrap`, `gcd`, `chinese_remainder`), `is_prime`, `factors`, `factorial`, `choose` |
| `std.c` | C strings and `rawptr` text: `strlen`, `to_string`, `to_string_lossy`, `str_eq` |
| `std.mem` | the arena behind a `context`: bind one and the stdlib allocates from it |

The house rules of the standard library (`DESIGN.md`): a result is a view or
an owned thing and the comment says which first; collections belong to the
caller; a function that allocates nothing is `#[no_context]`, which is what
gives a comparator its address; failure is a value, not a stop.

## Testing

```
cargo test
```

The gate is `crates/duxc/tests/e2e.rs`: every `tests/e2e/<name>/<name>.dux`
program is compiled with the built compiler, run, and its stdout compared
with the checked-in `.expected`. A fixture is a directory because a program
is one: a fixture may hold several packages, and one it shares with another
fixture lives under `tests/e2e/_packages/` and is joined by name. Directives
at the top of a fixture say what the run is given — `//@args`,
`//@stdin <file>`, `//@cwd <dir>`, `//@deps <dir>`, `//@exit <n>`,
`//@expect-error`, `//@stderr <text>`, `//@stderr_empty` — and the release
road re-runs every fixture
that does not say `//@debug_only`, in `--release`, against the same stdout.
The debug build's allocator reports unreleased blocks on stderr, so fixtures
pin their leak counts too: a new leak fails the suite.

`UPDATE_EXPECTED=1 cargo test` writes the `.expected` files for new fixtures.

## Layout

```
crates/dux_lexer      dux_parser      dux_hir       dux_diag      dux_source
crates/dux_codegen    dux_cinterop    dux_std       dux_driver
crates/dux_lsp        duxc            (the driver binary)
std/                  the standard library, in Dux, embedded at build time
example/              syntax probes, one per language area, one directory each (example/README.md)
tests/e2e/            one directory per program + pinned output; the gate on every commit
tests/interop/        C headers and libraries the importer must survive
docs/                 status.md, stdlib.md, traits.md (how traits are built)
DESIGN.md             the language as decided
```
