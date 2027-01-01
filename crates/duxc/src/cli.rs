use std::ffi::OsString;
use std::path::PathBuf;

use dux_driver::BoundsCheck;

/// What duxc answers to in the first argument after the program name.
const COMMANDS: [&str; 9] = [
    "version", "help", "check", "build", "run", "test", "fmt", "cimports", "lsp",
];

/// What duxc answers to in an option, without the leading marks.
const OPTIONS: [&str; 10] = [
    "version",
    "help",
    "out-dir",
    "deps",
    "release",
    "bounds-check",
    "emit",
    "target",
    "check",
    "json",
];

pub const USAGE: &str = "\
dux — a small systems language for games

USAGE:
    duxc <COMMAND> [FILE] [OPTIONS] [-- PROGRAM ARGS]

COMMANDS:
    version           print the compiler version
    check <file>      lex, parse, resolve and type check; report diagnostics, no code
                      generation; --out-dir says where what it said is remembered, so the
                      same text checked again is answered from memory
    build <file>      compile and link an executable
    run <file>        compile, link and execute, forwarding program arguments
    test [paths]      compile and run each #[test] function alone; a directory
                      lends its *_test.dux files at any depth, and no path means here
    fmt [paths]       rewrite .dux files in their canonical form, comments and all
    cimports <file>   report what the C importer saw, and everything it left out
    lsp               serve an editor over stdin and stdout (LSP, stdio)

OPTIONS:
    -o <path>         write the result to <path>
    --out-dir <dir>   scratch directory for objects (default: .dux-cache)
    --deps <dir>      a directory to scan for packages, besides the one the build is
                      rooted at; repeat it for each directory
    --release         optimise (default<O2>) instead of -O0
    -bounds-check=on|off|auto
                      stop at an out-of-bounds index (auto: debug builds only)
    --target=<triple> build for another machine (cross builds need --release)
    --emit=ir         write textual LLVM IR instead of linking
    --emit=ast        write the parsed AST dump instead of linking
    --emit=obj        keep the object file
    --emit=exe        link an executable (default)
    --check           with fmt: report unformatted files, change nothing
    -v                with test: show each test's own output even when it passed
    --json            with cimports: machine-readable report
    --help            show this message
";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Emit {
    Exe,
    Object,
    Ir,
    Ast,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Version,
    Help,
    Check {
        file: PathBuf,
        deps: Vec<PathBuf>,
        /// Where what the front end said is remembered, so the next `check` of
        /// the same text can say it again without reading it.
        out_dir: PathBuf,
    },
    Build {
        file: PathBuf,
        out: Option<PathBuf>,
        out_dir: PathBuf,
        release: bool,
        bounds_check: BoundsCheck,
        emit: Emit,
        target: Option<String>,
        deps: Vec<PathBuf>,
    },
    Run {
        file: PathBuf,
        out_dir: PathBuf,
        release: bool,
        bounds_check: BoundsCheck,
        args: Vec<String>,
        target: Option<String>,
        deps: Vec<PathBuf>,
    },
    Lsp {
        deps: Vec<PathBuf>,
    },
    Fmt {
        paths: Vec<PathBuf>,
        check: bool,
    },
    Cimports {
        file: PathBuf,
        json: bool,
        deps: Vec<PathBuf>,
    },
    Test {
        files: Vec<PathBuf>,
        out_dir: PathBuf,
        verbose: bool,
        deps: Vec<PathBuf>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum UsageError {
    NoCommand,
    UnknownCommand(String),
    MissingFile(&'static str),
    BadEmit(String),
    BadBounds(String),
    MissingValue(String),
    ExpectedOption(String),
}

impl UsageError {
    pub fn message(&self) -> String {
        match self {
            UsageError::NoCommand => "expected a command".to_string(),
            UsageError::UnknownCommand(name) => match dux_diag::similar_name(name, COMMANDS) {
                Some(meant) => {
                    format!("unknown command `{name}`: a command close to it is `{meant}`")
                }
                None => format!("unknown command `{name}`"),
            },
            UsageError::MissingFile(command) => {
                format!("`{command}` expects a .dux file")
            }
            UsageError::BadEmit(value) => {
                format!("`--emit={value}` is not one of ast, ir, obj, exe")
            }
            UsageError::BadBounds(value) => {
                format!("`-bounds-check={value}` is not one of auto, on, off")
            }
            UsageError::MissingValue(option) => format!("`{option}` expects a value"),
            UsageError::ExpectedOption(text) => {
                match dux_diag::similar_name(text.trim_start_matches('-'), OPTIONS) {
                    Some(meant) => {
                        format!(
                            "unexpected argument `{text}`: an option close to it is `--{meant}`"
                        )
                    }
                    None => format!("unexpected argument `{text}`"),
                }
            }
        }
    }
}

pub fn parse<I: IntoIterator<Item = OsString>>(argv: I) -> Result<Command, UsageError> {
    let argv: Vec<String> = argv
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let Some(command) = argv.first() else {
        return Err(UsageError::NoCommand);
    };
    let rest = &argv[1..];
    match command.as_str() {
        "version" | "--version" | "-V" => Ok(Command::Version),
        "help" | "--help" | "-h" => Ok(Command::Help),
        "check" => {
            let mut file = None;
            let mut deps = Vec::new();
            let mut out_dir = PathBuf::from(dux_defaults::OUT_DIR);
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                index += 1;
                match arg {
                    "--out-dir" => {
                        out_dir = PathBuf::from(value(rest, &mut index, "--out-dir")?)
                    }
                    "--deps" => deps.push(PathBuf::from(value(rest, &mut index, "--deps")?)),
                    "--help" | "-h" => return Ok(Command::Help),
                    other if other.starts_with('-') && other.len() > 1 => {
                        return Err(UsageError::ExpectedOption(other.to_string()))
                    }
                    other if file.is_none() => file = Some(PathBuf::from(other)),
                    other => return Err(UsageError::ExpectedOption(other.to_string())),
                }
            }
            Ok(Command::Check {
                file: file.ok_or(UsageError::MissingFile("check"))?,
                deps,
                out_dir,
            })
        }
        "build" | "b" => {
            let mut file = None;
            let mut out = None;
            let mut out_dir = PathBuf::from(dux_defaults::OUT_DIR);
            let mut release = false;
            let mut bounds_check = BoundsCheck::Auto;
            let mut emit = Emit::Exe;
            let mut target = None;
            let mut deps = Vec::new();
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                index += 1;
                match arg {
                    "-o" => out = Some(PathBuf::from(value(rest, &mut index, "-o")?)),
                    "--out-dir" => out_dir = PathBuf::from(value(rest, &mut index, "--out-dir")?),
                    "--deps" => deps.push(PathBuf::from(value(rest, &mut index, "--deps")?)),
                    "--release" => release = true,
                    other if other.starts_with("--target=") => {
                        target = Some(other.trim_start_matches("--target=").to_string())
                    }
                    "--help" | "-h" => return Ok(Command::Help),
                    other if is_bounds_check(other) => bounds_check = parse_bounds_check(other)?,
                    other if other.starts_with("--emit=") => {
                        emit = match other.trim_start_matches("--emit=") {
                            "ir" | "llvm-ir" => Emit::Ir,
                            "ast" => Emit::Ast,
                            "obj" | "object" => Emit::Object,
                            "exe" | "executable" => Emit::Exe,
                            other => return Err(UsageError::BadEmit(other.to_string())),
                        }
                    }
                    other if other.starts_with('-') && other.len() > 1 => {
                        return Err(UsageError::ExpectedOption(other.to_string()))
                    }
                    other => {
                        if file.is_some() {
                            return Err(UsageError::ExpectedOption(other.to_string()));
                        }
                        file = Some(PathBuf::from(other));
                    }
                }
            }
            Ok(Command::Build {
                file: file.ok_or(UsageError::MissingFile("build"))?,
                out,
                out_dir,
                release,
                bounds_check,
                emit,
                target,
                deps,
            })
        }
        "run" | "r" => {
            let mut file = None;
            let mut out_dir = PathBuf::from(dux_defaults::OUT_DIR);
            let mut release = false;
            let mut bounds_check = BoundsCheck::Auto;
            let mut args = Vec::new();
            let mut target = None;
            let mut deps = Vec::new();
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                index += 1;
                if arg == "--" {
                    args.extend(rest[index..].iter().cloned());
                    break;
                }
                match arg {
                    "--out-dir" => out_dir = PathBuf::from(value(rest, &mut index, "--out-dir")?),
                    "--deps" => deps.push(PathBuf::from(value(rest, &mut index, "--deps")?)),
                    "--release" => release = true,
                    other if other.starts_with("--target=") => {
                        target = Some(other.trim_start_matches("--target=").to_string())
                    }
                    other if is_bounds_check(other) => bounds_check = parse_bounds_check(other)?,
                    other if file.is_none() && !other.starts_with('-') => {
                        file = Some(PathBuf::from(other))
                    }
                    other => return Err(UsageError::ExpectedOption(other.to_string())),
                }
            }
            Ok(Command::Run {
                file: file.ok_or(UsageError::MissingFile("run"))?,
                out_dir,
                release,
                bounds_check,
                args,
                target,
                deps,
            })
        }
        "fmt" | "f" => {
            let mut paths = Vec::new();
            let mut check = false;
            for arg in rest {
                match arg.as_str() {
                    "--check" => check = true,
                    "--help" | "-h" => return Ok(Command::Help),
                    other if other.starts_with('-') && other.len() > 1 => {
                        return Err(UsageError::ExpectedOption(other.to_string()))
                    }
                    other => paths.push(PathBuf::from(other)),
                }
            }
            Ok(Command::Fmt { paths, check })
        }
        "test" | "t" => {
            let mut files = Vec::new();
            let mut out_dir = PathBuf::from(dux_defaults::OUT_DIR);
            let mut verbose = false;
            let mut deps = Vec::new();
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                index += 1;
                match arg {
                    "--out-dir" => out_dir = PathBuf::from(value(rest, &mut index, "--out-dir")?),
                    "--deps" => deps.push(PathBuf::from(value(rest, &mut index, "--deps")?)),
                    "-v" | "--verbose" => verbose = true,
                    "--help" | "-h" => return Ok(Command::Help),
                    other if other.starts_with('-') && other.len() > 1 => {
                        return Err(UsageError::ExpectedOption(other.to_string()))
                    }
                    other => files.push(PathBuf::from(other)),
                }
            }
            if files.is_empty() {
                files.push(PathBuf::from("."));
            }
            Ok(Command::Test {
                files,
                out_dir,
                verbose,
                deps,
            })
        }
        "lsp" => {
            let mut deps = Vec::new();
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                index += 1;
                match arg {
                    "--deps" => deps.push(PathBuf::from(value(rest, &mut index, "--deps")?)),
                    "--help" | "-h" => return Ok(Command::Help),
                    other => return Err(UsageError::ExpectedOption(other.to_string())),
                }
            }
            Ok(Command::Lsp { deps })
        }
        "cimports" => {
            let mut file = None;
            let mut json = false;
            let mut deps = Vec::new();
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                index += 1;
                match arg {
                    "--json" => json = true,
                    "--deps" => deps.push(PathBuf::from(value(rest, &mut index, "--deps")?)),
                    "--help" | "-h" => return Ok(Command::Help),
                    other if other.starts_with('-') && other.len() > 1 => {
                        return Err(UsageError::ExpectedOption(other.to_string()))
                    }
                    other => file = Some(PathBuf::from(other)),
                }
            }
            Ok(Command::Cimports {
                file: file.ok_or(UsageError::MissingFile("cimports"))?,
                json,
                deps,
            })
        }
        other => Err(UsageError::UnknownCommand(other.to_string())),
    }
}

fn value(rest: &[String], index: &mut usize, option: &str) -> Result<String, UsageError> {
    let taken = rest
        .get(*index)
        .cloned()
        .ok_or(UsageError::MissingValue(option.to_string()))?;
    *index += 1;
    Ok(taken)
}

fn is_bounds_check(arg: &str) -> bool {
    arg == "-bounds-check" || arg.starts_with("-bounds-check=")
}

fn parse_bounds_check(arg: &str) -> Result<BoundsCheck, UsageError> {
    let word = arg.split_once('=').map_or("", |(_, word)| word);
    BoundsCheck::parse(word).ok_or_else(|| UsageError::BadBounds(word.to_string()))
}

pub mod dux_defaults {
    pub const OUT_DIR: &str = ".dux-cache";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_command_and_an_option_spelled_nearly_right_are_named() {
        assert_eq!(
            UsageError::UnknownCommand("bulid".to_string()).message(),
            "unknown command `bulid`: a command close to it is `build`"
        );
        assert_eq!(
            UsageError::ExpectedOption("--relase".to_string()).message(),
            "unexpected argument `--relase`: an option close to it is `--release`"
        );
        assert_eq!(
            UsageError::UnknownCommand("ship".to_string()).message(),
            "unknown command `ship`"
        );
    }

    #[test]
    fn version_and_help_need_no_file() {
        assert_eq!(parse(argv(&["version"])), Ok(Command::Version));
        assert_eq!(parse(argv(&["--help"])), Ok(Command::Help));
    }

    #[test]
    fn test_defaults_to_here_and_takes_a_verbosity() {
        assert_eq!(
            parse(argv(&["test"])),
            Ok(Command::Test {
                files: vec![PathBuf::from(".")],
                out_dir: PathBuf::from(dux_defaults::OUT_DIR),
                verbose: false,
                deps: Vec::new(),
            })
        );
        assert_eq!(
            parse(argv(&[
                "t",
                "-v",
                "tests",
                "one.dux",
                "--out-dir",
                "scratch"
            ])),
            Ok(Command::Test {
                files: vec![PathBuf::from("tests"), PathBuf::from("one.dux")],
                out_dir: PathBuf::from("scratch"),
                verbose: true,
                deps: Vec::new(),
            })
        );
    }

    #[test]
    fn check_takes_a_single_file() {
        assert_eq!(
            parse(argv(&["check", "app.dux"])),
            Ok(Command::Check {
                file: PathBuf::from("app.dux"),
                deps: Vec::new(),
                out_dir: PathBuf::from(".dux-cache"),
            })
        );
        assert_eq!(
            parse(argv(&["check"])),
            Err(UsageError::MissingFile("check"))
        );
    }

    #[test]
    fn emit_ast_parses_and_bad_emits_still_reject() {
        assert_eq!(
            parse(argv(&["build", "app.dux", "--emit=ast"])),
            Ok(Command::Build {
                file: PathBuf::from("app.dux"),
                out: None,
                out_dir: PathBuf::from(".dux-cache"),
                release: false,
                bounds_check: BoundsCheck::Auto,
                emit: Emit::Ast,
                target: None,
                deps: Vec::new(),
            })
        );
    }

    #[test]
    fn build_options_are_parsed_in_any_order() {
        assert_eq!(
            parse(argv(&[
                "build",
                "app.dux",
                "--release",
                "-o",
                "out/app",
                "--emit=obj"
            ])),
            Ok(Command::Build {
                file: PathBuf::from("app.dux"),
                out: Some(PathBuf::from("out/app")),
                out_dir: PathBuf::from(".dux-cache"),
                release: true,
                bounds_check: BoundsCheck::Auto,
                emit: Emit::Object,
                target: None,
                deps: Vec::new(),
            })
        );
    }

    #[test]
    fn out_dir_defaults_and_overrides() {
        assert_eq!(
            parse(argv(&["build", "app.dux"])).unwrap(),
            Command::Build {
                file: PathBuf::from("app.dux"),
                out: None,
                out_dir: PathBuf::from(".dux-cache"),
                release: false,
                bounds_check: BoundsCheck::Auto,
                emit: Emit::Exe,
                target: None,
                deps: Vec::new(),
            }
        );
        let Command::Build { out_dir, .. } =
            parse(argv(&["build", "a.dux", "--out-dir", "tmp"])).unwrap()
        else {
            panic!("expected build");
        };
        assert_eq!(out_dir, PathBuf::from("tmp"));
    }

    #[test]
    fn run_forwards_everything_after_a_double_dash() {
        let parsed = parse(argv(&["run", "app.dux", "--", "-x", "--release", "tail"])).unwrap();
        let Command::Run { file, args, .. } = parsed else {
            panic!("expected run")
        };
        assert_eq!(file, PathBuf::from("app.dux"));
        assert_eq!(args, vec!["-x", "--release", "tail"]);
    }

    #[test]
    fn deps_repeat_and_reach_the_verb_that_reads_code() {
        assert_eq!(
            parse(argv(&[
                "check",
                "app.dux",
                "--deps",
                "vendor",
                "--deps",
                "../shared"
            ])),
            Ok(Command::Check {
                file: PathBuf::from("app.dux"),
                deps: vec![PathBuf::from("vendor"), PathBuf::from("../shared")],
                out_dir: PathBuf::from(".dux-cache"),
            })
        );
        let Command::Run { deps, .. } =
            parse(argv(&["run", "app.dux", "--deps", "libs", "--", "-x"])).unwrap()
        else {
            panic!("expected run");
        };
        assert_eq!(deps, vec![PathBuf::from("libs")]);
        let Command::Lsp { deps } = parse(argv(&["lsp", "--deps", "libs"])).unwrap() else {
            panic!("expected lsp");
        };
        assert_eq!(deps, vec![PathBuf::from("libs")]);
    }

    #[test]
    fn bounds_check_parses_and_rejects_nonsense() {
        let Command::Run { bounds_check, .. } =
            parse(argv(&["run", "app.dux", "-bounds-check=on"])).unwrap()
        else {
            panic!("expected run");
        };
        assert_eq!(bounds_check, BoundsCheck::On);
        assert_eq!(
            parse(argv(&["build", "app.dux", "-bounds-check=off"])),
            Ok(Command::Build {
                file: PathBuf::from("app.dux"),
                out: None,
                out_dir: PathBuf::from(".dux-cache"),
                release: false,
                bounds_check: BoundsCheck::Off,
                emit: Emit::Exe,
                target: None,
                deps: Vec::new(),
            })
        );
        assert_eq!(
            parse(argv(&["run", "app.dux", "-bounds-check=wonky"])),
            Err(UsageError::BadBounds("wonky".to_string()))
        );
    }

    #[test]
    fn cimports_takes_a_file_and_an_offering_of_json() {
        assert_eq!(
            parse(argv(&["cimports", "app.dux"])),
            Ok(Command::Cimports {
                file: PathBuf::from("app.dux"),
                json: false,
                deps: Vec::new(),
            })
        );
        assert_eq!(
            parse(argv(&["cimports", "app.dux", "--json"])),
            Ok(Command::Cimports {
                file: PathBuf::from("app.dux"),
                json: true,
                deps: Vec::new(),
            })
        );
        assert_eq!(
            parse(argv(&["cimports"])),
            Err(UsageError::MissingFile("cimports"))
        );
    }

    #[test]
    fn fmt_accepts_paths_and_the_check_flag() {
        assert_eq!(
            parse(argv(&["fmt"])),
            Ok(Command::Fmt {
                paths: vec![],
                check: false,
            })
        );
        assert_eq!(
            parse(argv(&["fmt", "src", "app.dux", "--check"])),
            Ok(Command::Fmt {
                paths: vec![PathBuf::from("src"), PathBuf::from("app.dux")],
                check: true,
            })
        );
        assert_eq!(
            parse(argv(&["fmt", "--dry-run"])),
            Err(UsageError::ExpectedOption("--dry-run".to_string()))
        );
    }

    #[test]
    fn bad_input_is_rejected_with_a_message() {
        assert_eq!(parse(argv(&[])), Err(UsageError::NoCommand));
        assert_eq!(
            parse(argv(&["teleport", "a.dux"])),
            Err(UsageError::UnknownCommand("teleport".to_string()))
        );
        assert_eq!(
            parse(argv(&["build", "a.dux", "--emit=ptx"])),
            Err(UsageError::BadEmit("ptx".to_string()))
        );
        assert_eq!(
            parse(argv(&["build", "a.dux", "-o"])),
            Err(UsageError::MissingValue("-o".to_string()))
        );
        assert_eq!(
            parse(argv(&["build", "a.dux", "-Werror"])),
            Err(UsageError::ExpectedOption("-Werror".to_string()))
        );
    }
}
