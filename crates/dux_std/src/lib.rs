//! The standard library, in the binary.
//!
//! `std` lives in this repository as Dux source beside the compiler that reads
//! it. A build script walks it and writes every package it holds into the
//! executable, keyed by the package name each file's own header wrote: a
//! program asks for `std.strings` and gets the very source this `duxc` was
//! built with, with no environment variable naming where the standard library
//! lives and no way for a compiler and its `std` to disagree about which one is
//! meant.

/// One package the binary carries: the name it answers, the file it came from,
/// and the source the file holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Package {
    pub name: &'static str,
    pub shown: &'static str,
    pub source: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/table.rs"));

/// The package an `import` names, when this build's standard library carries
/// it.
pub fn package(name: &str) -> Option<Package> {
    PACKAGES
        .iter()
        .copied()
        .find(|package| package.name == name)
}

/// Every package the binary carries, which is what a report of what `std`
/// ships reads from.
pub fn packages() -> Vec<Package> {
    PACKAGES.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prelude_is_in_the_binary() {
        let prelude = package("std.prelude").expect("the prelude travels with the compiler");
        assert!(
            prelude.source.contains("struct HashMap"),
            "the prelude that came out of the binary is not the one beside the compiler"
        );
    }

    #[test]
    fn a_package_this_standard_library_does_not_have_answers_none() {
        assert_eq!(package("std.never_written"), None);
        assert_eq!(package("world.physics"), None);
    }

    #[test]
    fn a_package_is_named_the_way_its_header_wrote_it() {
        assert_eq!(
            package("std.strings").map(|package| package.shown),
            Some("std/strings.dux")
        );
    }
}
