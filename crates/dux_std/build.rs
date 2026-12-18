use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// The standard library is part of the compiler, so the build reads it and
/// writes it into the binary: a `duxc` always carries the `std` it was built
/// with. Each package is keyed by the name its own header wrote — the name an
/// `import` says — and the file it came from is only ever what a diagnostic
/// calls it.
fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("../../std");
    println!("cargo:rerun-if-changed={}", root.display());

    let mut packages: Vec<(String, String, PathBuf)> = Vec::new();
    collect(&root, &root, &mut packages);
    packages.sort();
    // The directory's own note fires when a package comes or goes; each file
    // needs its own, or a changed `std` hides in a stale binary.
    for (_, _, file) in &packages {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    let mut table = String::from("pub const PACKAGES: &[Package] = &[\n");
    for (name, shown, file) in &packages {
        table.push_str(&format!(
            "    Package {{ name: {name:?}, shown: {shown:?}, source: include_str!({file:?}) }},\n",
            file = file.display().to_string(),
        ));
    }
    table.push_str("];\n");

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out.join("table.rs"), table).expect("the generated table is writable");
}

fn collect(root: &Path, dir: &Path, packages: &mut Vec<(String, String, PathBuf)>) {
    let entries = fs::read_dir(dir).expect("the standard library is there to embed");
    for entry in entries {
        let path = entry.expect("a readable entry").path();
        if path.is_dir() {
            collect(root, &path, packages);
            continue;
        }
        if path.extension().is_none_or(|tail| tail != "dux") {
            continue;
        }
        let within = path
            .strip_prefix(root)
            .expect("inside the standard library");
        let shown = format!("std/{}", within.display());
        let text = fs::read_to_string(&path).expect("a standard library file is readable");
        let name = header(&text).unwrap_or_else(|| {
            panic!(
                "{} writes no `package` header: a standard library file names the package it is",
                shown
            )
        });
        packages.push((name, shown, path));
    }
}

/// The package a file declares: the name on the `package` line that leads it,
/// past whatever comment opens the file.
fn header(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        return line
            .strip_prefix("package ")?
            .split_whitespace()
            .next()
            .map(|name| name.to_string());
    }
    None
}
