//! The standard library, in the binary.
//!
//! `std` lives in this repository as Dux source beside the compiler that reads
//! it. A build script walks it and writes the text of every module into the
//! executable, so a program asks for `std/strings` and gets the very source
//! this `duxc` was built with — no environment variable naming where the
//! standard library lives, and no way for a compiler and its `std` to disagree
//! about which one is meant.

include!(concat!(env!("OUT_DIR"), "/table.rs"));

/// The source of the module an `import` names, when this build's standard
/// library carries it.
pub fn source(path: &str) -> Option<&'static str> {
    MODULES
        .iter()
        .find(|(module, _, _)| *module == path)
        .map(|(_, _, text)| *text)
}

/// What that module is called where a diagnostic names it.
pub fn name(path: &str) -> Option<&'static str> {
    MODULES
        .iter()
        .find(|(module, _, _)| *module == path)
        .map(|(_, shown, _)| *shown)
}

/// Every module the binary carries, which is what a report of what `std` ships
/// reads from.
pub fn paths() -> Vec<&'static str> {
    MODULES.iter().map(|(module, _, _)| *module).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prelude_is_in_the_binary() {
        let prelude = source("std/prelude").expect("the prelude travels with the compiler");
        assert!(
            prelude.contains("struct HashMap"),
            "the prelude that came out of the binary is not the one beside the compiler"
        );
    }

    #[test]
    fn a_module_this_standard_library_does_not_have_answers_none() {
        assert!(source("std/never_written").is_none());
        assert!(source("world/physics").is_none());
    }

    #[test]
    fn a_module_is_named_the_way_it_is_written() {
        assert_eq!(name("std/strings"), Some("std/strings.dux"));
        assert_eq!(name("std/prelude"), Some("std/prelude.dux"));
    }
}
