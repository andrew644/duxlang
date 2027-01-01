use std::path::{Path, PathBuf};
use std::process::Command;

const FIXTURE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/e2e");
const EXAMPLE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../example");
const SCRATCH_DIR: &str = env!("CARGO_TARGET_TMPDIR");
const TESTSRC_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/testsrc");
const PROJECTS_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/projects");

#[derive(Debug)]
struct Spec {
    name: String,
    fixture: PathBuf,
    expected: PathBuf,
    expect_error: Option<String>,
    expected_exit: i32,
    expected_stderr: Vec<String>,
    require_clean_stderr: bool,
    release: bool,
    debug_only: bool,
    program_args: Vec<String>,
    stdin: Option<PathBuf>,
    working_dir: Option<PathBuf>,
    /// Extra directories to scan for packages, as the fixture wrote them —
    /// relative to `tests/e2e`, where the shared packages live.
    deps: Vec<PathBuf>,
}

impl Spec {
    fn load(path: PathBuf) -> Spec {
        let stem = path
            .file_stem()
            .expect("fixture has a file stem")
            .to_string_lossy()
            .to_string();
        let source = std::fs::read_to_string(&path).expect("fixture is readable");
        let expected = path.with_extension("expected");
        let mut spec = Spec {
            name: stem.clone(),
            fixture: path,
            expected,
            expect_error: None,
            expected_exit: 0,
            expected_stderr: Vec::new(),
            require_clean_stderr: false,
            release: false,
            debug_only: false,
            program_args: Vec::new(),
            stdin: None,
            working_dir: None,
            deps: Vec::new(),
        };
        for line in source.lines() {
            let Some(directive) = line.trim().strip_prefix("//@") else {
                continue;
            };
            let mut words = directive.split_whitespace();
            match words.next() {
                Some("exit") => {
                    spec.expected_exit = words
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or_else(|| panic!("{}: `//@exit` needs a number", spec.name));
                }
                Some("expect-error") => {
                    spec.expect_error = Some(
                        words
                            .next()
                            .unwrap_or_else(|| {
                                panic!("{}: `//@expect-error` needs a code", spec.name)
                            })
                            .to_string(),
                    );
                }
                Some("stderr") => {
                    spec.expected_stderr
                        .push(directive["stderr".len()..].trim().to_string());
                }
                Some("stderr_empty") => spec.require_clean_stderr = true,
                Some("release") => spec.release = true,
                Some("debug_only") => spec.debug_only = true,
                Some("args") => spec.program_args = words.map(String::from).collect(),
                Some("stdin") => {
                    let name = words
                        .next()
                        .unwrap_or_else(|| panic!("{}: `//@stdin` needs a file", spec.name));
                    spec.stdin = Some(Path::new(FIXTURE_DIR).join(name));
                }
                Some("deps") => {
                    let name = words
                        .next()
                        .unwrap_or_else(|| panic!("{}: `//@deps` needs a directory", spec.name));
                    spec.deps.push(Path::new(FIXTURE_DIR).join(name));
                }
                Some("cwd") => {
                    let name = words
                        .next()
                        .unwrap_or_else(|| panic!("{}: `//@cwd` needs a directory", spec.name));
                    spec.working_dir = Some(Path::new(FIXTURE_DIR).join(name));
                }
                Some(other) => panic!("{}: unknown directive `//@{other}`", spec.name),
                None => {}
            }
        }
        spec
    }
}

/// A program is a directory and the file the directory is named for:
/// `tests/e2e/arena/arena.dux`, `example/hello/hello.dux`. A directory with no
/// file of its own — a shared package, a folder of test input — is nobody's
/// program.
fn programs(dir: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{dir} is readable: {e}"))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .map(|directory| {
            let stem = directory.file_name().expect("a named directory");
            directory.join(stem).with_extension("dux")
        })
        .filter(|program| program.is_file())
        .collect();
    found.sort();
    found
}

fn fixture(stem: &str) -> PathBuf {
    Path::new(FIXTURE_DIR)
        .join(stem)
        .join(format!("{stem}.dux"))
}

fn example(stem: &str) -> PathBuf {
    Path::new(EXAMPLE_DIR)
        .join(stem)
        .join(format!("{stem}.dux"))
}

fn specs() -> Vec<Spec> {
    let mut found: Vec<Spec> = programs(FIXTURE_DIR).into_iter().map(Spec::load).collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

struct Run {
    stdout: String,
    stderr: String,
    code: i32,
}

fn duxc(spec: &Spec, verb: &str) -> Run {
    let scratch = Path::new(SCRATCH_DIR).join(&spec.name);
    let _ = std::fs::remove_dir_all(&scratch);
    let mut command = Command::new(env!("CARGO_BIN_EXE_duxc"));
    command.arg(verb).arg(&spec.fixture);
    for dir in &spec.deps {
        command.arg("--deps").arg(dir);
    }
    if spec.release {
        command.arg("--release");
    }
    if verb == "run" {
        command.arg("--out-dir").arg(&scratch);
        if !spec.program_args.is_empty() {
            command.arg("--");
            command.args(&spec.program_args);
        }
        if let Some(dir) = &spec.working_dir {
            command.current_dir(dir);
        }
        if let Some(input) = &spec.stdin {
            let file = std::fs::File::open(input)
                .unwrap_or_else(|e| panic!("{}: `//@stdin` {}: {e}", spec.name, input.display()));
            command.stdin(std::process::Stdio::from(file));
        }
    }
    let output = command.output().expect("duxc is runnable");
    Run {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code().unwrap_or(-1),
    }
}

/// The `-O2` promise: past the first optimization the program is the same
/// program. Every fixture that does not live in debug machinery runs in the
/// release build too, and its stdout must arrive exactly as the debug build
/// pinned it. Fixtures marked `//@debug_only` are the debug runtime's own —
/// guard pages, poison, bounds traps — and the release build never
/// promised them. A leak report is debug-only speech too, so the release
/// road reads stdout and exit codes and stays quiet about stderr.
#[test]
fn the_release_build_prints_what_the_debug_build_pinned_across_the_corpus() {
    let failures: Vec<String> = specs()
        .into_iter()
        .filter(|spec| !spec.debug_only && !spec.release)
        .filter_map(|spec| evaluate_release(spec).err())
        .collect();
    assert!(
        failures.is_empty(),
        "{} release fixture(s) disagreed with their debug pins:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

fn evaluate_release(spec: Spec) -> Result<(), String> {
    let spec = Spec {
        release: true,
        ..spec
    };
    let run = duxc(&spec, "run");
    if let Some(code) = &spec.expect_error {
        if run.code == 0 {
            return Err(format!(
                "{}: the release build compiled a program the debug build refused",
                spec.name
            ));
        }
        if !run.stderr.contains(code.as_str()) {
            return Err(format!(
                "{}: the release build refused with something else:\n{}",
                spec.name, run.stderr
            ));
        }
        return Ok(());
    }
    let expected = std::fs::read_to_string(&spec.expected)
        .unwrap_or_else(|e| panic!("{}: no .expected ({e})", spec.name));
    if run.stdout != expected {
        return Err(format!(
            "{}: release stdout differs\n--- expected ---\n{expected}--- actual ---\n{}",
            spec.name, run.stdout
        ));
    }
    if run.code != spec.expected_exit {
        return Err(format!(
            "{}: release exit code {} but expected {}",
            spec.name, run.code, spec.expected_exit
        ));
    }
    if spec.require_clean_stderr && !run.stderr.is_empty() {
        return Err(format!(
            "{}: release stderr is not empty:\n{}",
            spec.name, run.stderr
        ));
    }
    Ok(())
}

fn update_expected() -> bool {
    std::env::var_os("UPDATE_EXPECTED").is_some()
}

fn evaluate(spec: &Spec) -> Result<(), String> {
    match &spec.expect_error {
        Some(code) => {
            let run = duxc(spec, "build");
            if run.code == 0 {
                return Err(format!(
                    "{}: expected a compile error {code}, but it compiled\nstdout: {}",
                    spec.name, run.stdout
                ));
            }
            if !run.stderr.contains(code) {
                return Err(format!(
                    "{}: expected diagnostic {code}, got:\n{}",
                    spec.name, run.stderr
                ));
            }
            for needle in &spec.expected_stderr {
                if !run.stderr.contains(needle) {
                    return Err(format!(
                        "{}: stderr does not contain {needle:?}, got:\n{}",
                        spec.name, run.stderr
                    ));
                }
            }
            Ok(())
        }
        None => {
            let run = duxc(spec, "run");
            if update_expected() {
                std::fs::write(&spec.expected, &run.stdout)
                    .expect("the .expected file is writable");
            }
            let expected = std::fs::read_to_string(&spec.expected).unwrap_or_else(|e| {
                panic!(
                    "{}: no {} ({e}); run `UPDATE_EXPECTED=1 cargo test` to create it",
                    spec.name,
                    spec.expected.display()
                )
            });
            if run.stdout != expected {
                return Err(format!(
                    "{}: stdout differs\n--- expected ---\n{expected}\n--- actual ---\n{}\n--- stderr ---\n{}",
                    spec.name, run.stdout, run.stderr
                ));
            }
            if run.code != spec.expected_exit {
                return Err(format!(
                    "{}: exit code {} but expected {}",
                    spec.name, run.code, spec.expected_exit
                ));
            }
            if spec.require_clean_stderr && !run.stderr.is_empty() {
                return Err(format!(
                    "{}: stderr is not empty:\n{}",
                    spec.name, run.stderr
                ));
            }
            for needle in &spec.expected_stderr {
                if !run.stderr.contains(needle) {
                    return Err(format!(
                        "{}: stderr does not contain {needle:?}, got:\n{}",
                        spec.name, run.stderr
                    ));
                }
            }
            Ok(())
        }
    }
}

#[test]
fn the_normative_hello_example_compiles_runs_and_prints_exactly_hello_world() {
    let hello = example("hello");
    let scratch = Path::new(SCRATCH_DIR).join("example_hello");
    let _ = std::fs::remove_dir_all(&scratch);
    let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("run")
        .arg(&hello)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("duxc is runnable");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(
        stderr, "",
        "the normative hello example must compile cleanly"
    );
    assert_eq!(output.status.code(), Some(0), "stdout: {stdout}");
    assert_eq!(stdout, "Hello, world!\n");
}

#[test]
fn the_normative_sum_types_example_compiles_runs_and_prints_the_shapes() {
    let sums = example("sum_types");
    let scratch = Path::new(SCRATCH_DIR).join("example_sum_types");
    let _ = std::fs::remove_dir_all(&scratch);
    let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("run")
        .arg(&sums)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("duxc is runnable");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        !stderr.contains("error["),
        "the sum-type example must compile cleanly:\n{stderr}"
    );
    assert_eq!(output.status.code(), Some(0), "stdout: {stdout}");
    assert_eq!(
        stdout,
        "area=12.5664\narea=12\narea=0\n0 -> zero\n2 -> small\n7 -> single digit\n\
         -5 -> negative -5\n42 -> big\nload save1.dux\n"
    );
}

#[test]
fn a_built_binary_carries_the_line_table() {
    let hello = example("hello");
    let scratch = Path::new(SCRATCH_DIR).join("example_hello_debug");
    let _ = std::fs::remove_dir_all(&scratch);
    let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("build")
        .arg(&hello)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("duxc is runnable");
    assert_eq!(output.status.code(), Some(0), "build must succeed");
    let bytes = std::fs::read(scratch.join("hello")).expect("the built binary");
    let has_section = |needle: &str| {
        bytes
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    };
    assert!(
        has_section(".debug_line"),
        "the binary must carry a DWARF line table"
    );
    assert!(
        has_section(".debug_info"),
        "the binary must carry DWARF subprogram info"
    );
}

#[test]
fn the_normative_option_and_result_example_runs_the_whole_way_through() {
    let sample = example("option_result");
    let scratch = Path::new(SCRATCH_DIR).join("example_option_result");
    let _ = std::fs::remove_dir_all(&scratch);
    let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("run")
        .arg(&sample)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("duxc is runnable");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(output.status.code(), Some(0), "stdout: {stdout}");
    assert_eq!(
        stderr, "",
        "the Option/Result example compiles cleanly and holds no memory:\n{stderr}"
    );
    assert_eq!(
        stdout,
        "slot = 42\nerror: `slot2` holds no number\nerror: `slot3` is off the board\n\
         quick slot = 42\nquick error: not a number\n\
         parsed 42\nvalue=7\nnothing found\nforced=7\n\
         chain=placed\ntwo steps=3\nnothing to walk=-1\n\
         taken=7\nmaking one\nstood in=9\nrow=7\n"
    );
}

#[test]
fn every_example_dumps_its_ast_so_milestone_gaps_never_hide_the_tree() {
    let scratch = Path::new(SCRATCH_DIR).join("ast-dumps");
    let _ = std::fs::remove_dir_all(&scratch);
    let mut offenders = Vec::new();
    for path in programs(EXAMPLE_DIR) {
        let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
            .arg("build")
            .arg(&path)
            .arg("--emit=ast")
            .arg("--out-dir")
            .arg(&scratch)
            .output()
            .expect("duxc is runnable");
        let stem = path
            .file_stem()
            .expect("stem")
            .to_string_lossy()
            .to_string();
        let dump = scratch.join(format!("{stem}.ast"));
        if output.status.code() != Some(0) || !dump.exists() {
            offenders.push(format!(
                "{}: exit {:?}, dump exists {}, stderr: {}",
                path.display(),
                output.status.code(),
                dump.exists(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    assert!(
        offenders.is_empty(),
        "`--emit=ast` failed for:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn every_example_parses_so_the_review_samples_stay_the_target_surface() {
    let mut offenders = Vec::new();
    for path in programs(EXAMPLE_DIR) {
        let run = duxc_check(&path);
        let syntax: Vec<&str> = run
            .stderr
            .lines()
            .filter(|line| {
                line.contains("error[E0001]")
                    || line.contains("error[E0002]")
                    || line.contains("error[E0005]")
                    || line.contains("error[E0006]")
                    || line.contains("error[E0008]")
            })
            .collect();
        if !syntax.is_empty() {
            offenders.push(format!("{}:\n{}", path.display(), syntax.join("\n")));
        }
    }
    assert!(
        offenders.is_empty(),
        "the parser cannot read these normative examples:\n\n{}",
        offenders.join("\n\n")
    );
}

fn duxc_check(path: &Path) -> Run {
    let home = Path::new(SCRATCH_DIR).join("said");
    std::fs::create_dir_all(&home).expect("the scratch directory is creatable");
    let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("check")
        .arg(path)
        .args(["--out-dir", &home.display().to_string()])
        .output()
        .expect("duxc is runnable");
    Run {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code().unwrap_or(-1),
    }
}

#[test]
fn the_overloads_example_answers_operators_by_trait_in_both_builds() {
    let path = example("overloads");
    let scratch = Path::new(SCRATCH_DIR).join("overloads-example");
    let _ = std::fs::remove_dir_all(&scratch);
    let expected = "sum 5 7 9\nscaled 2 4 6\ndot 32\nneg -1 -2 -3\neq true false true\nlt true false\nle true false\nge true false\nor 3 and 1 not 4294967294 shl 16\nusage 3\nlattice 7 overloaded\n";
    for release in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_duxc"));
        command.arg("run").arg(&path).arg("--out-dir").arg(&scratch);
        if release {
            command.arg("--release");
        }
        let output = command.output().expect("duxc is runnable");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    }
}

#[test]
fn the_generics_example_is_the_m5_proof_that_runs() {
    let path = example("generics");
    let scratch = Path::new(SCRATCH_DIR).join("generics-example");
    let _ = std::fs::remove_dir_all(&scratch);
    let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("run")
        .arg(&path)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("duxc is runnable");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "7\n2.5\n9\npair=1 one grid0=0 p3=3\nright 42\nsum=6 hp=30 mp=10 keys=2\n"
    );
}

#[test]
fn the_bitwise_example_runs_the_flag_set_in_both_builds() {
    let path = example("bitwise");
    let scratch = Path::new(SCRATCH_DIR).join("bitwise-example");
    let _ = std::fs::remove_dir_all(&scratch);
    let expected = "join=3 meet=1 differ=1\nturned over=4294967292\nset=17\ncleared=16\nsampled\ntoggled=0\nstepped=128 back=16\nuntyped=1099511627776\nimage=640x480 usage=544\nplain usage=8\nreadback=17 wide=4294967313\nseen=255 bits=15\n";
    for release in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_duxc"));
        command.arg("run").arg(&path).arg("--out-dir").arg(&scratch);
        if release {
            command.arg("--release");
        }
        let output = command.output().expect("duxc is runnable");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    }
}

#[test]
fn no_example_hangs_or_panics_the_compiler() {
    let home = Path::new(SCRATCH_DIR).join("said");
    std::fs::create_dir_all(&home).expect("the scratch directory is creatable");
    for path in programs(EXAMPLE_DIR) {
        let output = Command::new("timeout")
            .arg("20")
            .arg(env!("CARGO_BIN_EXE_duxc"))
            .arg("check")
            .arg(&path)
            .args(["--out-dir", &home.display().to_string()])
            .output()
            .expect("`timeout` and duxc are both runnable");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_ne!(
            output.status.code(),
            Some(124),
            "{}: duxc did not finish in 20 seconds",
            path.display()
        );
        assert!(
            !stderr.contains("panicked"),
            "{}: duxc panicked\n{stderr}",
            path.display()
        );
    }
}

#[test]
fn the_corpus_is_not_empty() {
    assert!(
        !specs().is_empty(),
        "no .dux fixtures found in {FIXTURE_DIR}: the e2e gate would pass vacuously"
    );
}

#[test]
fn every_fixture_compiles_runs_and_matches_its_expected_stdout() {
    let failures: Vec<String> = specs()
        .iter()
        .filter_map(|spec| evaluate(spec).err())
        .collect();
    assert!(
        failures.is_empty(),
        "{} e2e fixture(s) failed:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn every_run_fixture_ships_an_expected_file() {
    let missing: Vec<String> = specs()
        .into_iter()
        .filter(|s| s.expect_error.is_none() && !s.expected.exists())
        .map(|s| s.name)
        .collect();
    assert!(
        missing.is_empty(),
        "fixtures without a .expected file: {missing:?} (run `UPDATE_EXPECTED=1 cargo test`)"
    );
}

fn run_example(stem: &str) -> Run {
    let path = example(stem);
    let scratch = Path::new(SCRATCH_DIR).join(format!("example_{stem}"));
    let _ = std::fs::remove_dir_all(&scratch);
    let output = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("run")
        .arg(&path)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("duxc is runnable");
    Run {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code().unwrap_or(-1),
    }
}

#[test]
fn the_normative_pointers_example_walks_a_list_with_no_null_in_it() {
    let run = run_example("pointers");
    assert_eq!(run.stderr, "", "the pointer example must compile cleanly");
    assert_eq!(run.code, 0, "stdout: {}", run.stdout);
    assert_eq!(
        run.stdout,
        "n=3 through the pointer=3\nhops=2\nlen=4 first=10 last=40\n[0]=20\n[1]=30\n\n\
         base=10 third=30\nthrough rawptr=30\n"
    );
}

#[test]
fn the_normative_control_flow_example_runs_every_loop_and_a_match() {
    let run = run_example("control_flow");
    assert_eq!(
        run.stderr, "",
        "the control-flow example must compile cleanly"
    );
    assert_eq!(run.code, 0, "stdout: {}", run.stdout);
    assert_eq!(
        run.stdout,
        "i=1\ni=2\ni=3\n10 20 30 \n[0]=10 [1]=20 [2]=30 \ntick tick tick \ntock tock tock \ntick 3 tick 2 tick 1 \n\
         x=5\nodd medium\nbody\nruns first\nruns second\n"
    );
}

fn dux_test(tag: &str, args: &[&str]) -> (String, String, i32) {
    let out_dir = Path::new(SCRATCH_DIR).join(format!("dux-test-cache-{tag}"));
    let _ = std::fs::remove_dir_all(&out_dir);
    let run = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("test")
        .arg("--out-dir")
        .arg(out_dir.to_str().expect("utf-8 scratch"))
        .args(args)
        .output()
        .expect("the compiler runs");
    (
        String::from_utf8_lossy(&run.stdout).into_owned(),
        String::from_utf8_lossy(&run.stderr).into_owned(),
        run.status.code().unwrap_or(-1),
    )
}

#[test]
fn a_manifest_grows_the_package_roots_and_vouches_for_its_cdeps() {
    let project = Path::new(PROJECTS_DIR).join("adventure");
    let out_dir = Path::new(SCRATCH_DIR).join("manifest-project");
    let _ = std::fs::remove_dir_all(&out_dir);
    let run = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("run")
        .arg(&project)
        .arg("--out-dir")
        .arg(&out_dir)
        .output()
        .expect("the compiler runs");
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "hello adventure bytes=15\nroom_covers=true bound_grows=true\n",
        "the vendored module and the manifest's zlib both answered, whatever bound that zlib computes"
    );
}

#[test]
fn a_manifest_that_vouches_for_a_missing_package_says_so() {
    let project = Path::new(PROJECTS_DIR).join("stray");
    let out_dir = Path::new(SCRATCH_DIR).join("manifest-stray");
    let _ = std::fs::remove_dir_all(&out_dir);
    let run = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("run")
        .arg(&project)
        .arg("--out-dir")
        .arg(&out_dir)
        .output()
        .expect("the compiler runs");
    assert_ne!(run.status.code(), Some(0));
    let said = String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(
        said.contains("definitely-not-a-package"),
        "the manifest's promise is what failed: {said}"
    );
    assert!(
        !said.contains("should not get here"),
        "the program never ran: {said}"
    );
}

#[test]
fn dux_test_runs_each_test_alone_and_main_stays_home() {
    let fixture = Path::new(TESTSRC_DIR)
        .join("passing_test")
        .join("passing_test.dux");
    let (said, complained, code) = dux_test("passing", &[fixture.to_str().expect("utf-8 path")]);
    assert_eq!(code, 0, "stdout:{said}stderr:{complained}");
    assert_eq!(
        said,
        "test doubling_doubles ... ok\ntest heap_answers_once_released ... ok\n2 passed, 0 failed\n"
    );
}

#[test]
fn dux_test_reports_a_failed_assertion_and_keeps_running_the_rest() {
    let fixture = Path::new(TESTSRC_DIR)
        .join("failing_test")
        .join("failing_test.dux");
    let (said, _complained, code) = dux_test("failing", &[fixture.to_str().expect("utf-8 path")]);
    assert_eq!(code, 1, "stdout:{said}");
    assert_eq!(
        said,
        format!(
            "test keeps_its_word ... ok\ntest breaks_its_word ... FAILED (exit 2)\n  \
             | dux: assertion failed at {}:10\n1 passed, 1 failed\n",
            fixture.display()
        )
    );
}

#[test]
fn dux_test_fails_a_test_that_holds_memory_after_finishing() {
    let fixture = Path::new(TESTSRC_DIR)
        .join("leaky_test")
        .join("leaky_test.dux");
    let (said, _complained, code) = dux_test("leaky", &[fixture.to_str().expect("utf-8 path")]);
    assert_eq!(code, 1, "stdout:{said}");
    assert_eq!(
        said,
        format!(
            "test forgets_to_release ... FAILED (leaked memory)\n  \
             | dux:   leaked 4 bytes, allocated at {}:5\n  \
             | dux: leaked 1 allocation(s), 4 byte(s)\n0 passed, 1 failed\n",
            fixture.display()
        )
    );
}

#[test]
fn dux_test_lends_a_directory_its_test_files_in_order() {
    let (said, _complained, code) = dux_test("directory", &[TESTSRC_DIR]);
    assert_eq!(code, 1, "stdout:{said}");
    let lines: Vec<&str> = said
        .lines()
        .filter(|line| line.starts_with("test ") || line.ends_with("failed"))
        .collect();
    assert_eq!(
        lines,
        [
            "test keeps_its_word ... ok",
            "test breaks_its_word ... FAILED (exit 2)",
            "test assert_sleeps_and_assert_always_stays_up ... FAILED (exit 2)",
            "test forgets_to_release ... FAILED (leaked memory)",
            "test found_at_any_depth ... ok",
            "test doubling_doubles ... ok",
            "test heap_answers_once_released ... ok",
            "4 passed, 3 failed",
        ]
    );
}

#[test]
fn dux_test_says_so_when_a_file_has_no_tests() {
    let fixture = fixture("debug_types");
    let (said, complained, code) = dux_test("none", &[fixture.to_str().expect("utf-8 path")]);
    assert_eq!(code, 1, "stdout:{said}");
    assert!(
        complained.contains("writes no `#[test]` function"),
        "stderr:{complained}"
    );
}

#[test]
fn the_debugger_stops_on_dux_lines_and_prints_dux_values() {
    let fixture = fixture("debug_types");
    let source = std::fs::read_to_string(&fixture).expect("the fixture is readable");
    let printed = source
        .lines()
        .position(|line| line.trim_start().starts_with("println"))
        .expect("the fixture prints something")
        + 1;
    let scratch = Path::new(SCRATCH_DIR).join("lldb-smoke");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch is writable");
    let object = scratch.join("program");
    let build = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("build")
        .arg(&fixture)
        .arg("-o")
        .arg(&object)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("the compiler runs");
    assert_eq!(
        build.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let debugger = ["lldb-23", "lldb"]
        .iter()
        .map(|tool| {
            Command::new(tool)
                .arg("-b")
                .args([
                    "-o",
                    &format!("breakpoint set --file debug_types.dux --line {printed}"),
                ])
                .args(["-o", "run"])
                .args(["-o", "frame variable"])
                .args(["-o", "continue"])
                .arg(&object)
                .output()
        })
        .find_map(|attempt| attempt.ok())
        .expect("lldb is runnable");
    let saw = String::from_utf8_lossy(&debugger.stdout).into_owned();
    assert!(
        debugger.status.success(),
        "lldb failed:{}",
        String::from_utf8_lossy(&debugger.stderr)
    );
    for wanted in [
        "debug_types.dux:",
        "(Vec3) big = (x = 2, y = 4, z = 6)",
        "(int[3]) cells = ([0] = 4, [1] = 5, [2] = 6)",
        "length = 2",
        "Tick = (0 = 9)",
        "exited with status = 0",
    ] {
        assert!(
            saw.contains(wanted),
            "the debugger never showed {wanted}:\n{saw}"
        );
    }
}

#[test]
fn the_debug_info_describes_the_program_the_way_a_debugger_reads_it() {
    let fixture = fixture("debug_types");
    let scratch = Path::new(SCRATCH_DIR).join("debug-types");
    let _ = std::fs::remove_dir_all(&scratch);
    let object = scratch.join("program");
    std::fs::create_dir_all(&scratch).expect("scratch is writable");
    let build = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("build")
        .arg(&fixture)
        .arg("-o")
        .arg(&object)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("the compiler runs");
    assert_eq!(
        build.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let dump = ["llvm-dwarfdump-23", "llvm-dwarfdump"]
        .iter()
        .map(|tool| Command::new(tool).arg("--debug-info").arg(&object).output())
        .find_map(|attempt| attempt.ok())
        .expect("llvm-dwarfdump is runnable");
    assert!(
        dump.status.success(),
        "llvm-dwarfdump failed: {}",
        String::from_utf8_lossy(&dump.stderr)
    );
    let dwarf = String::from_utf8_lossy(&dump.stdout).into_owned();
    for wanted in [
        "DW_TAG_structure_type",
        "DW_AT_name\t(\"Vec3\")",
        "DW_AT_name\t(\"x\")",
        "DW_AT_name\t(\"Event::Tick\")",
        "DW_TAG_array_type",
        "DW_TAG_variable",
        "DW_AT_name\t(\"big\")",
        "DW_AT_name\t(\"k\")",
    ] {
        assert!(
            dwarf.contains(wanted),
            "the debug info does not say {wanted}:\n{dwarf}"
        );
    }
}

#[test]
fn what_no_call_reaches_never_reaches_the_object() {
    let stem = "a_function_no_call_reaches_never_reaches_the_object";
    let scratch = Path::new(SCRATCH_DIR).join("no-call-reaches");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch is writable");
    let object = scratch.join("program.o");
    let build = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("build")
        .arg(fixture(stem))
        .arg("--emit=obj")
        .arg("-o")
        .arg(&object)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("the compiler runs");
    assert_eq!(
        build.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let symbols = symbols_in(&object);
    assert!(
        symbols.contains("sung"),
        "the function a call names is in the object:\n{symbols}"
    );
    assert!(
        !symbols.contains("never_asked"),
        "a function no call reaches was written into the object:\n{symbols}"
    );
}

/// What no call reaches is never built at all, so a body inside a ring of
/// calls that nothing enters is gone too: the walk that decides does not have
/// to enter the ring to know nothing arrives there.
#[test]
fn a_cycle_no_call_enters_never_reaches_the_object() {
    let stem = "a_cycle_no_call_reaches_never_reaches_the_object";
    let scratch = Path::new(SCRATCH_DIR).join("no-cycle-reached");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch is writable");
    let object = scratch.join("program.o");
    let build = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("build")
        .arg(fixture(stem))
        .arg("--emit=obj")
        .arg("-o")
        .arg(&object)
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("the compiler runs");
    assert_eq!(
        build.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let symbols = symbols_in(&object);
    assert!(
        symbols.contains("checked"),
        "the function a call names is in the object:\n{symbols}"
    );
    for name in ["odd", "even"] {
        assert!(
            !symbols.contains(name),
            "a ring of calls nothing enters was written into the object: {name}\n{symbols}"
        );
    }
}

/// The names an object file holds, as `nm` spells them.
fn symbols_in(object: &Path) -> String {
    let read = ["nm", "nm-23"]
        .iter()
        .map(|tool| Command::new(tool).arg(object).output())
        .find_map(|attempt| attempt.ok())
        .expect("nm is runnable");
    assert!(
        read.status.success(),
        "nm failed on {}: {}",
        object.display(),
        String::from_utf8_lossy(&read.stderr)
    );
    String::from_utf8_lossy(&read.stdout).into_owned()
}

#[test]
fn one_object_carries_the_program_and_one_entry_carries_each_test() {
    let scratch = Path::new(SCRATCH_DIR).join("test-objects");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch is writable");
    let run = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("test")
        .arg(Path::new(TESTSRC_DIR).join("passing_test"))
        .arg("--out-dir")
        .arg(&scratch)
        .output()
        .expect("the compiler runs");
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let shared = names_in(&scratch.join("passing_test-harness.o"));
    let entry = names_in(&scratch.join("passing_test-doubling_doubles.o"));
    for written in [
        "dux_test_doubling_doubles",
        "dux_test_heap_answers_once_released",
    ] {
        assert!(
            shared.contains(written),
            "the program's object does not hold the entry {written}:\n{shared}"
        );
    }
    assert!(
        !defined(&shared, "main"),
        "the entry the link calls belongs to the entry object:\n{shared}"
    );
    assert!(
        defined(&entry, "main") && entry.contains("dux_test_doubling_doubles"),
        "the entry object is the call and nothing else:\n{entry}"
    );
    assert!(
        !entry.contains("heap_answers_once_released"),
        "one test's entry names another test:\n{entry}"
    );
    assert!(
        !entry.contains("dux.runtime"),
        "the runtime belongs where the allocations happen:\n{entry}"
    );
}

fn names_in(object: &Path) -> String {
    let read = ["nm", "nm-23"]
        .iter()
        .map(|tool| Command::new(tool).arg(object).output())
        .find_map(|attempt| attempt.ok())
        .expect("nm is runnable");
    assert!(
        read.status.success(),
        "nm failed on {}: {}",
        object.display(),
        String::from_utf8_lossy(&read.stderr)
    );
    String::from_utf8_lossy(&read.stdout).into_owned()
}

fn defined(symbols: &str, name: &str) -> bool {
    symbols
        .lines()
        .any(|line| line.ends_with(&format!(" {name}")) && !line.starts_with('U'))
}

#[test]
fn cimports_names_what_crossed_and_what_the_header_kept_back() {
    let report = fixture("c_header_lib");
    let text = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .args(["cimports", report.to_str().expect("utf-8 path")])
        .output()
        .expect("the compiler runs");
    let said = String::from_utf8_lossy(&text.stdout);
    assert!(
        said.contains("edge (cedge.h)") && said.contains("6 declaration(s) crossed"),
        "the namespace reports itself:\n{said}"
    );
    assert!(
        !said.contains("cedge_wide_flag"),
        "a `static const` crosses as a constant, not as a skipped variable:\n{said}"
    );
    assert!(
        said.contains("cedge_visits - the variable belongs to one translation unit"),
        "a name that did not cross says why:\n{said}"
    );
    let json = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .args(["cimports", "--json", report.to_str().expect("utf-8 path")])
        .output()
        .expect("the compiler runs");
    let said = String::from_utf8_lossy(&json.stdout);
    assert!(
        said.starts_with("[{\"namespace\":\"edge\"") && said.contains("\"skipped\":["),
        "the same report, machine-readable:\n{said}"
    );
}
#[test]
fn a_cross_built_hello_is_a_windows_executable() {
    if !Path::new("/usr/x86_64-w64-mingw32").is_dir() {
        eprintln!("this machine has no mingw sysroot to cross into");
        return;
    }
    let out_dir = Path::new(SCRATCH_DIR).join("cross-windows");
    let exe = out_dir.join("hello.exe");
    let _ = std::fs::remove_dir_all(&out_dir);
    let build = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("build")
        .arg(example("hello"))
        .arg("--target=x86_64-pc-windows-gnu")
        .arg("--release")
        .arg("-o")
        .arg(&exe)
        .arg("--out-dir")
        .arg(&out_dir)
        .output()
        .expect("the compiler runs");
    assert_eq!(
        build.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let listing = Command::new("file").arg(&exe).output().expect("file runs");
    let said = String::from_utf8_lossy(&listing.stdout).into_owned();
    assert!(
        said.contains("PE32+") && said.contains("x86-64"),
        "the object answers to Windows, not this machine: {said}"
    );
}

#[test]
fn a_cross_build_without_release_says_the_debug_runtime_stays_home() {
    let out_dir = Path::new(SCRATCH_DIR).join("cross-debug");
    let _ = std::fs::remove_dir_all(&out_dir);
    let build = Command::new(env!("CARGO_BIN_EXE_duxc"))
        .arg("build")
        .arg(example("hello"))
        .arg("--target=x86_64-pc-windows-gnu")
        .arg("--out-dir")
        .arg(&out_dir)
        .output()
        .expect("the compiler runs");
    assert_ne!(build.status.code(), Some(0));
    let said = String::from_utf8_lossy(&build.stderr).into_owned();
    assert!(
        said.contains("--release"),
        "the program was told how to cross: {said}"
    );
}

/// A directory outside this repository, so that nothing above it — including
/// this repository's own `std/` — is in a position to answer an import.
fn beyond_repository(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "dux-std-in-binary-{}-{}-{tag}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch outside the repository");
    dir
}

fn written(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().expect("a module directory"))
        .expect("the module directory is creatable");
    std::fs::write(&path, text).expect("the scratch program is writable");
    path
}

fn run_beyond(program: &Path, out_dir: &Path, library: Option<&Path>) -> (String, String, i32) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_duxc"));
    command.env_remove("DUX_STDLIB");
    if let Some(library) = library {
        command.env("DUX_STDLIB", library);
    }
    let run = command
        .arg("run")
        .arg(program)
        .arg("--out-dir")
        .arg(out_dir)
        .current_dir(program.parent().expect("the program has a directory"))
        .output()
        .expect("duxc is runnable");
    (
        String::from_utf8_lossy(&run.stdout).into_owned(),
        String::from_utf8_lossy(&run.stderr).into_owned(),
        run.status.code().unwrap_or(-1),
    )
}

#[test]
fn a_program_beyond_the_repository_reads_the_std_written_into_the_binary() {
    let dir = beyond_repository("carried");
    let program = written(
        &dir,
        "app.dux",
        "package main\n\nimport std.strings\n\nfn main() {\n    parts := strings.split(\"a,b,c\", \",\")\n    defer parts.destroy()\n    println($\"count={} first={}\", parts.len(), parts.get(1).unwrap_or(\"?\"))\n    println($\"{}\", strings.parse_int(\"-42\").unwrap_or(0))\n    bag: HashMap<string, i32> = HashMap<string, i32>.new()\n    defer bag.destroy()\n    bag.insert(\"hp\", 30)\n    println($\"hp={}\", bag.get(\"hp\").unwrap_or(0))\n}\n",
    );
    let (stdout, stderr, code) = run_beyond(&program, &dir, None);
    assert_eq!(
        code, 0,
        "a program with no environment to ask needs no more than the binary: {stderr}"
    );
    assert_eq!(stderr, "", "and it says nothing about it: {stdout}");
    assert_eq!(stdout, "count=3 first=b\n-42\nhp=30\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_standard_library_root_the_environment_names_still_answers_first() {
    let dir = beyond_repository("override");
    let library = dir.join("library");
    written(
        &library,
        "std/strings.dux",
        "package std.strings\n\nfn shout() -> string {\n    return \"the root the environment named\"\n}\n",
    );
    let program = written(
        &dir,
        "app.dux",
        "package main\n\nimport std.strings\n\nfn main() {\n    println($\"{}\", strings.shout())\n}\n",
    );
    let (stdout, stderr, code) = run_beyond(&program, &dir, Some(&library));
    assert_eq!(code, 0, "the root that was named answers first: {stderr}");
    assert_eq!(stdout, "the root the environment named\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_std_directory_beside_the_program_lends_nothing_to_an_import() {
    let dir = beyond_repository("stray-std");
    written(
        &dir,
        "app/std/strings.dux",
        "fn shout() -> string {\n    return \"the one beside the program\"\n}\n",
    );
    let program = written(
        &dir,
        "app/app.dux",
        "package main\n\nimport std.strings\n\nfn main() {\n    println($\"{}\", strings.shout())\n}\n",
    );
    let (stdout, stderr, code) = run_beyond(&program, &dir, None);
    assert_ne!(
        code, 0,
        "a `std` directory beside a program is not the standard library: {stdout}"
    );
    assert!(
        stderr.contains("shout"),
        "and the complaint names what the binary's own standard library lacks: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
