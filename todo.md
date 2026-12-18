# TODO

- Help message has todo!(). This function doesn't exist. Remove references to rust functions that don't exist in dux.
- duxc removes blank lines between other lines of code. It is valid to have blank lines in a dux file.
- Instead of using the """ strings, keep only r"" and $"" strings but now support \" escaped quotes to allow for quotes in strings.
- We have multiple ways of writting the same code. Example byte is u8. Examine all duplicate ways of writting things and reduce them. There should ideally be one way to write things.
- global and const need to be re-though.
- global doesn't work for global memo := HashMap<>.new(). Figure-out how to support running code at the start for setup like this. Check how rust, odin, etc do this.

- Type inference
    examples of what should work:

        strings.is_upper('A')

        test := 5
        parse_i8(test)

        thing := my_func() // returns a u64
        print_u64(thing) // takes a u64

- Duxlang should produce static binaries where possible. This will require reducing the reliance on C libs for the stdlib. Look into using musl for static binaries.
- Windows support.
- Investigate doing something like rust derive. Does this make the compiler much slower?
- impl Eq for bool -> why not use self == other
- iterators need some work

