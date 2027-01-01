mod cli;

use cli::{Command, Emit, USAGE};
use dux_driver::{BoundsCheck, BuildRequest, Emit as DriverEmit, Optimization};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const LLVM_VERSION: &str = "23.1";

fn main() -> ExitCode {
    let stderr = std::io::stderr();
    let mut err = stderr.lock();
    let command = match cli::parse(std::env::args_os().skip(1)) {
        Ok(command) => command,
        Err(problem) => {
            let _ = writeln!(err, "error: {}", problem.message());
            let _ = write!(err, "\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    match command {
        Command::Help => {
            let _ = write!(std::io::stdout(), "{USAGE}");
            ExitCode::SUCCESS
        }
        Command::Version => {
            let _ = writeln!(
                std::io::stdout(),
                "dux {} (LLVM {}, inkwell feature llvm23-1)",
                env!("CARGO_PKG_VERSION"),
                LLVM_VERSION
            );
            ExitCode::SUCCESS
        }
        Command::Check { file, deps } => check(&file, &deps, &mut err),
        Command::Build {
            file,
            out,
            out_dir,
            release,
            bounds_check,
            emit,
            target,
            deps,
        } => build(
            &BuildArgs {
                file: &file,
                out: out.as_deref(),
                out_dir: &out_dir,
                release,
                bounds_check,
                emit,
                target: target.as_deref(),
                deps: &deps,
            },
            &mut err,
        ),
        Command::Run {
            file,
            out_dir,
            release,
            bounds_check,
            args,
            target,
            deps,
        } => {
            let request = request(
                &file,
                &out_dir,
                release,
                bounds_check,
                DriverEmit::Execute,
                target,
                &deps,
            );
            let mut stdout = std::io::stdout();
            match dux_driver::run(&request, &args, &mut stdout) {
                Ok(code) => ExitCode::from(exit_of(code)),
                Err(failure) => {
                    failure.report(&mut err);
                    ExitCode::FAILURE
                }
            }
        }
        Command::Lsp { deps } => match dux_lsp::stdio(&deps) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                let _ = writeln!(err, "the language server stopped: {e}");
                ExitCode::FAILURE
            }
        },
        Command::Fmt { paths, check } => fmt(&paths, check, &mut err),
        Command::Cimports { file, json, deps } => cimports(&file, json, &deps, &mut err),
        Command::Test {
            files,
            out_dir,
            verbose,
            deps,
        } => test(&files, &out_dir, verbose, &deps, &mut err),
    }
}

fn test(
    files: &[PathBuf],
    out_dir: &Path,
    verbose: bool,
    deps: &[PathBuf],
    err: &mut impl Write,
) -> ExitCode {
    let mut passed = 0;
    let mut failed = 0;
    let mut seen = 0;
    for path in files {
        for file in test_files(path) {
            seen += 1;
            match dux_driver::run_tests(&file, out_dir, verbose, deps, &mut std::io::stdout()) {
                Ok((p, f)) => {
                    passed += p;
                    failed += f;
                }
                Err(problem) => {
                    problem.report(err);
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    if seen == 0 {
        let where_ = files
            .iter()
            .map(|path| format!("`{}`", path.display()))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(err, "error[E0100]: no test file is written in {where_}");
        let _ = writeln!(
            err,
            "  = note: a test file is named `_test.dux`, and a directory lends its own at any depth"
        );
        let _ = writeln!(
            err,
            "  = help: write one, or name the file to run: `duxc test path/to/one_test.dux`"
        );
        return ExitCode::FAILURE;
    }
    let _ = writeln!(std::io::stdout(), "{passed} passed, {failed} failed");
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A named file is itself; a directory lends the `*_test.dux` files under it,
/// at any depth, sorted so the run order is the same every time. A package
/// keeps its tests in `tests/` and the gate is one word: `duxc test`.
fn test_files(path: &Path) -> Vec<PathBuf> {
    if !path.is_dir() {
        return vec![path.to_path_buf()];
    }
    let mut found: Vec<PathBuf> = Vec::new();
    let mut walking: Vec<PathBuf> = vec![path.to_path_buf()];
    while let Some(dir) = walking.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let found_here = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if found_here.is_dir() {
                // A dot directory is somebody else's business: the build
                // cache holds one object file per test, and naming it as a
                // test source would be a loop.
                if !name.starts_with('.') {
                    walking.push(found_here);
                }
                continue;
            }
            if found_here.extension().is_some_and(|end| end == "dux")
                && found_here
                    .file_stem()
                    .is_some_and(|stem| stem.to_string_lossy().ends_with("_test"))
            {
                found.push(found_here);
            }
        }
    }
    found.sort();
    found
}

fn cimports(file: &Path, json: bool, deps: &[PathBuf], err: &mut impl Write) -> ExitCode {
    match dux_driver::cimports_with(file, deps) {
        Ok(namespaces) => {
            if json {
                let _ = writeln!(std::io::stdout(), "{}", namespaces_json(&namespaces));
                return ExitCode::SUCCESS;
            }
            if namespaces.is_empty() {
                let _ = writeln!(std::io::stdout(), "{} imports no C headers", file.display());
                return ExitCode::SUCCESS;
            }
            for namespace in &namespaces {
                let _ = writeln!(
                    std::io::stdout(),
                    "{} ({}) - {} declaration(s) crossed, {} skipped",
                    namespace.namespace,
                    namespace.header,
                    namespace.crossed.len(),
                    namespace.skipped.len()
                );
                for skip in &namespace.skipped {
                    let _ = writeln!(
                        std::io::stdout(),
                        "  skipped: {} - {}",
                        skip.name,
                        skip.reason
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(failure) => {
            failure.report(err);
            ExitCode::FAILURE
        }
    }
}

fn namespaces_json(namespaces: &[dux_driver::CNamespace]) -> String {
    let mut out = String::from("[");
    for (at, namespace) in namespaces.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            r#"{{"namespace":"{}","header":"{}","crossed":[{}],"skipped":[{}]}}"#,
            escape(&namespace.namespace),
            escape(&namespace.header),
            namespace
                .crossed
                .iter()
                .map(|name| format!(r#""{}""#, escape(name)))
                .collect::<Vec<_>>()
                .join(","),
            namespace
                .skipped
                .iter()
                .map(|skip| {
                    format!(
                        r#"{{"name":"{}","reason":"{}"}}"#,
                        escape(&skip.name),
                        escape(&skip.reason)
                    )
                })
                .collect::<Vec<_>>()
                .join(","),
        ));
    }
    out.push(']');
    out
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for letter in text.chars() {
        match letter {
            '\\' => out.push_str(r"\\"),
            '"' => out.push_str(r#"\""#),
            other => out.push(other),
        }
    }
    out
}

fn fmt(paths: &[PathBuf], check: bool, err: &mut impl Write) -> ExitCode {
    let mut files = Vec::new();
    let mut failed = false;
    let roots: Vec<&Path> = if paths.is_empty() {
        vec![Path::new(".")]
    } else {
        paths.iter().map(|p| p.as_path()).collect()
    };
    for root in roots {
        if !collect_dux_files(root, &mut files, err) {
            failed = true;
        }
    }
    files.sort();
    files.dedup();
    let mut unformatted = Vec::new();
    let mut keep = false;
    for file in &files {
        match dux_driver::format_path(file) {
            Ok(formatted) => {
                if !formatted.lost.is_empty() {
                    let _ = writeln!(
                        err,
                        "{}: {} comment(s) have no line to live on, so {} keeps its text",
                        file.display(),
                        formatted.lost.len(),
                        file.display()
                    );
                    keep = true;
                    continue;
                }
                if formatted.text == formatted.original {
                    continue;
                }
                if check {
                    unformatted.push(file.clone());
                } else {
                    match std::fs::write(file, &formatted.text) {
                        Ok(()) => {
                            let _ = writeln!(std::io::stdout(), "formatted {}", file.display());
                        }
                        Err(e) => {
                            report_io(err, file, e);
                            failed = true;
                        }
                    }
                }
            }
            Err(failure) => {
                failure.report(err);
                failed = true;
            }
        }
    }
    if failed || keep {
        return ExitCode::FAILURE;
    }
    if check {
        if !unformatted.is_empty() {
            for file in &unformatted {
                let _ = writeln!(err, "not formatted: {}", file.display());
            }
            return ExitCode::FAILURE;
        }
        let _ = writeln!(std::io::stdout(), "all {} file(s) formatted", files.len());
    }
    ExitCode::SUCCESS
}

fn collect_dux_files(root: &Path, files: &mut Vec<PathBuf>, err: &mut impl Write) -> bool {
    if root.is_dir() {
        let entries = match std::fs::read_dir(root) {
            Ok(entries) => entries,
            Err(e) => {
                report_io(err, root, e);
                return false;
            }
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect();
        children.sort();
        let mut ok = true;
        for child in children {
            if child.is_dir() {
                ok &= collect_dux_files(&child, files, err);
            } else if child.extension().is_some_and(|e| e == "dux") {
                files.push(child);
            }
        }
        ok
    } else if root.extension().is_some_and(|e| e == "dux") {
        files.push(root.to_path_buf());
        true
    } else {
        let diagnostic = dux_diag::Diagnostic::error(
            dux_diag::code::SOURCE_IO,
            format!("{} is not a .dux file or directory", root.display()),
        );
        dux_driver::report(&dux_driver::SourceMap::new(), &[diagnostic], err);
        false
    }
}

fn report_io(err: &mut impl Write, path: &Path, error: std::io::Error) {
    let diagnostic = dux_diag::Diagnostic::error(
        dux_diag::code::SOURCE_IO,
        format!("cannot access {}: {error}", path.display()),
    );
    dux_driver::report(&dux_driver::SourceMap::new(), &[diagnostic], err);
}

fn check(file: &Path, deps: &[PathBuf], err: &mut impl Write) -> ExitCode {
    match dux_driver::analyze_with(file, deps) {
        Ok(analyzed) => {
            dux_driver::report(&analyzed.sources, &analyzed.diagnostics, err);
            if analyzed.has_errors() {
                return ExitCode::FAILURE;
            }
            let _ = writeln!(
                std::io::stdout(),
                "no errors: package {}, {} function(s), {} warning(s)",
                dux_driver::entry_package(&analyzed.program),
                analyzed.program.functions().count(),
                dux_driver::warning_count(&analyzed.diagnostics)
            );
            ExitCode::SUCCESS
        }
        Err(failure) => {
            failure.report(err);
            ExitCode::FAILURE
        }
    }
}

struct BuildArgs<'a> {
    file: &'a Path,
    out: Option<&'a Path>,
    out_dir: &'a Path,
    release: bool,
    bounds_check: BoundsCheck,
    emit: Emit,
    target: Option<&'a str>,
    deps: &'a [PathBuf],
}

fn build(args: &BuildArgs<'_>, err: &mut impl Write) -> ExitCode {
    let BuildArgs {
        file,
        out,
        out_dir,
        release,
        bounds_check,
        emit,
        target,
        deps,
    } = *args;
    let target = target.map(str::to_string);
    let driver_emit = match emit {
        Emit::Exe => DriverEmit::Execute,
        Emit::Object => DriverEmit::Object,
        Emit::Ir => DriverEmit::LlvmIr,
        Emit::Ast => DriverEmit::Ast,
    };
    let request = request(
        file,
        out_dir,
        release,
        bounds_check,
        driver_emit,
        target,
        deps,
    );
    match dux_driver::build(&request, out) {
        Ok(artifact) => {
            let written = match (out, emit) {
                (Some(path), _) => path.display().to_string(),
                (None, Emit::Exe) => artifact.executable.display().to_string(),
                (None, Emit::Object) => artifact.object.display().to_string(),
                (None, Emit::Ir) => artifact.object.with_extension("ll").display().to_string(),
                (None, Emit::Ast) => artifact.object.display().to_string(),
            };
            // A build that kept what was already there says so rather than
            // claiming a file it did not write.
            let message = if artifact.reused && out.is_none() {
                format!("left {written} as it was")
            } else {
                format!("wrote {written}")
            };
            let _ = writeln!(std::io::stdout(), "{message}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            failure.report(err);
            ExitCode::FAILURE
        }
    }
}

fn request<'a>(
    file: &'a Path,
    out_dir: &Path,
    release: bool,
    bounds_check: BoundsCheck,
    emit: DriverEmit,
    target: Option<String>,
    deps: &[PathBuf],
) -> BuildRequest<'a> {
    BuildRequest {
        source: file,
        deps: deps.to_vec(),
        out_dir: out_dir.to_path_buf(),
        emit,
        bounds_check,
        target,
        opt_level: if release {
            Optimization::Balanced
        } else {
            Optimization::None
        },
    }
}

fn exit_of(code: i32) -> u8 {
    if code == 0 {
        0
    } else if !(0..=255).contains(&code) {
        1
    } else {
        code as u8
    }
}

#[cfg(test)]
mod tests {
    use super::{exit_of, fmt, test_files};
    use std::path::Path;

    fn shape(name: &str, source: &str) -> (String, String, std::process::ExitCode) {
        let root = std::env::temp_dir().join(format!("dux-fmt-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("t.dux");
        std::fs::write(&file, source).unwrap();
        let mut err = Vec::new();
        let code = fmt(std::slice::from_ref(&file), false, &mut err);
        let text = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        (text, String::from_utf8_lossy(&err).into_owned(), code)
    }

    #[test]
    fn formatting_keeps_the_comments_it_is_given() {
        let (text, err, code) = shape(
            "keeps",
            "// the entry.\nfn main() {\n    x := 1 // one\n    // done\n}\n",
        );
        assert_eq!(code, std::process::ExitCode::SUCCESS, "{err}");
        assert_eq!(
            text,
            "// the entry.\nfn main() {\n    x := 1 // one\n    // done\n}\n"
        );
        assert!(err.is_empty(), "{err}");
    }

    #[test]
    fn a_comment_with_nowhere_to_live_leaves_the_file_alone() {
        let source = "fn main() {\n    f(1, // between two arguments\n     2)\n}\n";
        let (text, err, code) = shape("nowhere", source);
        assert_eq!(code, std::process::ExitCode::FAILURE);
        assert_eq!(
            text, source,
            "a file the printer cannot lay down honestly is not touched"
        );
        assert!(err.contains("keeps its text"), "{err}");
    }

    #[test]
    fn a_directory_lends_its_tests_from_any_depth() {
        let root = std::env::temp_dir().join(format!("dux-test-discovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tests/deep")).unwrap();
        std::fs::create_dir_all(root.join(".dux-cache")).unwrap();
        std::fs::write(root.join("tests/top_test.dux"), "").unwrap();
        std::fs::write(root.join("tests/deep/nested_test.dux"), "").unwrap();
        std::fs::write(root.join("tests/helpers.dux"), "").unwrap();
        std::fs::write(root.join(".dux-cache/hidden_test.dux"), "").unwrap();

        let found = test_files(Path::new(&root));
        let names: Vec<String> = found
            .iter()
            .map(|path| path.strip_prefix(&root).unwrap().display().to_string())
            .collect();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            names,
            vec!["tests/deep/nested_test.dux", "tests/top_test.dux"]
        );
    }

    #[test]
    fn child_exit_codes_are_clamped_to_a_byte() {
        assert_eq!(exit_of(0), 0);
        assert_eq!(exit_of(3), 3);
        assert_eq!(exit_of(-1), 1);
        assert_eq!(exit_of(300), 1);
    }

    #[test]
    fn version_names_the_llvm_it_was_built_against() {
        assert_eq!(super::LLVM_VERSION, "23.1");
    }
}
