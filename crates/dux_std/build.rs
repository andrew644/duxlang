use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// The standard library is part of the compiler, so the build reads it and
/// writes it into the binary: a `duxc` always carries the `std` it was built
/// with, and a program needs no environment variable to find one.
fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("../../std");
    println!("cargo:rerun-if-changed={}", root.display());

    let mut modules: Vec<(String, String, PathBuf)> = Vec::new();
    collect(&root, &root, &mut modules);
    modules.sort();
    // The directory's own note fires when a module comes or goes; each file
    // needs its own, or a changed `std` hides in a stale binary.
    for (_, _, file) in &modules {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    let mut table = String::from("pub const MODULES: &[(&str, &str, &str)] = &[\n");
    for (path, shown, file) in &modules {
        table.push_str(&format!(
            "    ({path:?}, {shown:?}, include_str!({file:?})),\n",
            file = file.display().to_string(),
        ));
    }
    table.push_str("];\n");

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out.join("table.rs"), table).expect("the generated table is writable");
}

fn collect(root: &Path, dir: &Path, modules: &mut Vec<(String, String, PathBuf)>) {
    let entries = fs::read_dir(dir).expect("the standard library is there to embed");
    for entry in entries {
        let path = entry.expect("a readable entry").path();
        if path.is_dir() {
            collect(root, &path, modules);
            continue;
        }
        if path.extension().is_none_or(|tail| tail != "dux") {
            continue;
        }
        let within = path
            .strip_prefix(root)
            .expect("inside the standard library");
        let shown = format!("std/{}", within.display());
        modules.push((shown.trim_end_matches(".dux").to_string(), shown, path));
    }
}
