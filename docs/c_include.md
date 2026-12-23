# C import

A C header is read by a `c_import` block. The block names the namespace its
declarations answer to, and holds everything the header and the link need.

``` dux
c_import sdl {
    include: "SDL2/SDL.h",
    link: "SDL2",
    pkg_config: "sdl2",
    flag: "-DFOO=1",
    define: "USE_SDL2_LIBS" = "1",
}

// private version
private c_import sdl {
    include: "SDL2/SDL.h",
}
```

## The keys

| key | what it does |
|---|---|
| `include: "path"` | a header for libclang to read; write it once per header |
| `link: "name"` | a library for the link line (`-lname`) |
| `pkg_config: "name"` | asks pkg-config: `--cflags` feeds the header read, `--libs` feeds the link |
| `flag: "-DFOO=1"` | a compiler flag for this namespace's translation unit |
| `define: "NAME" = "1"` | a `#define` written above the includes, so the header reads it |

Every value is a string. Keys may be written as many times as needed. A
`c_import` with no `include` is refused: a namespace that reads no header is
a package, and a package is the name at the top of a file.

## The old spellings

`#[c_include("time.h")] namespace time;` is answered with what to write now,
the same way `mod` and `pub` were.
