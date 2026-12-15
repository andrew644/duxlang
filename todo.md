# TODO

- Allow blank functions. They will just be a nop.
- Multi line comments with /* */
- Exhaustive match - if not exhaustive it should be a compiler error.
- iterators
- Literals for binary 0b11011 is 11011 in binary.
- Multi line string literal with triple quotes """ multiline string here """
- Arguments to a function can optionally match the names. Example: pow(base=5, exponent=2)
- Support default arguments to functions  fn test(a: i32 = 5, s: string = "") can be called with test() test(2) or test(1, "string here")
- option chaining with .?
- null coalescing with ??
- error propagation with ? at the end of something that returns a result.
- Support closures. Syntax is like this: map(fn (n: i32) -> i32 { return n + 1 }) Similar to the normal fn definition, but without a name. This should also capture local variables.
- Improve type inference. Types should be optional in many places when they can be infered from function arguments, return values, etc.
- Fix the package system. You should import packages not files. Each dux file needs to declare a package name (main is the default when not specified.) Any number of files makes up a package. There isn't any relation to the directory or path. However we will only check for dux files that are the specified build directory or and sub directories of the main build path. Example: duxc build .  will check everything in . and all sub directories.
- Duxlang should produce static binaries where possible. This will require reducing the reliance on C libs for the stdlib.
- Windows support.

