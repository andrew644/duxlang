# TODO

- Closures should capture local variables. Writing an anonymous `fn` where a value goes, lifting it, and calling it is done (D51); a `fn` value is a one-word address, so capture needs a wider closure value that carries an environment (OPEN-7) and the std slots rewritten to take it.
- Improve type inference. Types should be optional in many places when they can be infered from function arguments, return values, etc.
- Fix the package system. You should import packages not files. Each dux file needs to declare a package name (main is the default when not specified.) Any number of files makes up a package. There isn't any relation to the directory or path. However we will only check for dux files that are the specified build directory or and sub directories of the main build path. Example: duxc build .  will check everything in . and all sub directories.
- Duxlang should produce static binaries where possible. This will require reducing the reliance on C libs for the stdlib.
- Windows support.

