# dux

A systems language designed for gamedev. This project is mostly vibecoded.
However, this readme is entirely human written.

## Features
- Implicit context passed to functions carrying the allocator.
- LLVM backend for optimized binaries.
- Sum types
- Generics
- Traits
- Closures
- Defer
- C interop
- LSP
- Code formatter


## Example code
``` dux
import std.algo
import std.sort

fn main() {
    numbers: [i64; 5] = [5, 1, 4, 2, 3]

    squared := List<i64>.new()
    defer squared.destroy()
    algo.map(&numbers, &squared, fn (n) {
        return n * n
    })

    sort.sort(&numbers, fn (a, b) {
        return a > b
    })
}
```
