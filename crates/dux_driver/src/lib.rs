use dux_ast::{
    AttributeArgument, Block, CSetup, Decl, Expr, FnDecl, Ident, Import, Imports, MatchArm,
    MatchBody, NamespaceDecl, Pattern, Program, Stmt, Type,
};
use dux_codegen::{CompiledModule, OptLevel, Options};
use dux_diag::{code, render, similar_name, Diagnostic, Severity};
use dux_parser::parse;
pub mod key;
pub mod manifest;
pub mod said;

use dux_source::{FileId, Span};
pub use key::BuildKey;
pub use manifest::{find_manifest, parse_manifest, Manifest};
use rayon::prelude::*;
pub use said::Saying;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

pub use dux_codegen::BoundsCheck;
pub use dux_codegen::OptLevel as Optimization;
pub use dux_source::SourceMap;

pub const DEFAULT_OUTPUT_DIR: &str = ".dux-cache";

#[derive(Debug)]
pub struct Analyzed {
    pub sources: SourceMap,
    pub file: FileId,
    pub program: Program,
    pub diagnostics: Vec<Diagnostic>,
    /// The C translation units the program asked for, ready to compile.
    pub c_units: Vec<CUnit>,
    /// What each `c_import` namespace became: the names that crossed
    /// and the names that did not, with the reason each one did not.
    pub c_namespaces: Vec<CNamespace>,
}

/// One `c_import` namespace, as the reader saw it. This is what
/// `dux cimports` reads out.
#[derive(Debug)]
pub struct CNamespace {
    pub namespace: String,
    pub header: String,
    pub crossed: Vec<String>,
    pub skipped: Vec<dux_cinterop::Skipped>,
}

/// One `c_import` namespace's translation unit: the source (include
/// plus the wrappers that give `static inline` definitions a name), and
/// everything the compiler needs to make bitcode of it.
#[derive(Clone, Debug)]
pub struct CUnit {
    pub headers: Vec<String>,
    pub source: String,
    pub flags: Vec<String>,
    pub include_paths: Vec<String>,
}

impl Analyzed {
    pub fn has_errors(&self) -> bool {
        dux_diag::has_errors(&self.diagnostics)
    }
}

#[derive(Debug)]
pub struct Failure {
    pub sources: SourceMap,
    pub diagnostics: Vec<Diagnostic>,
}

impl Failure {
    fn bare(diagnostics: Vec<Diagnostic>) -> Failure {
        Failure {
            sources: SourceMap::new(),
            diagnostics,
        }
    }

    pub fn has_errors(&self) -> bool {
        dux_diag::has_errors(&self.diagnostics)
    }

    pub fn report(&self, stderr: &mut impl std::io::Write) {
        report(&self.sources, &self.diagnostics, stderr);
    }
}

pub fn report(sources: &SourceMap, diagnostics: &[Diagnostic], stderr: &mut impl std::io::Write) {
    for diagnostic in diagnostics {
        let _ = writeln!(stderr, "{}", render(sources, diagnostic));
    }
}

pub fn analyze(path: &std::path::Path) -> Result<Analyzed, Failure> {
    analyze_with(path, &[])
}

/// As `analyze`, for a build that was told about packages living outside the
/// directory it is rooted at. Each directory `deps` names is walked whole,
/// exactly as the root itself is.
pub fn analyze_with(path: &std::path::Path, deps: &[PathBuf]) -> Result<Analyzed, Failure> {
    let entry = entry_file(path);
    let text = std::fs::read_to_string(&entry)
        .map_err(|error| Failure::bare(vec![cannot_read(path, &entry, error)]))?;
    analyze_text_with(&entry, text, deps)
}

/// A file the command named is not there. The directory it was looked for in
/// is worth showing, because a program is usually one rename away.
fn cannot_read(named: &Path, entry: &Path, error: std::io::Error) -> Diagnostic {
    let mut diagnostic = if named.is_dir() {
        Diagnostic::error(
            code::SOURCE_IO,
            format!("`{}` holds no `main.dux` to build", named.display()),
        )
    } else {
        Diagnostic::error(
            code::SOURCE_IO,
            format!("cannot read {}: {error}", entry.display()),
        )
    };
    let dir = entry
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut beside: Vec<String> = std::fs::read_dir(dir)
        .map(|reading| {
            reading
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".dux"))
                .collect()
        })
        .unwrap_or_default();
    beside.sort();
    if named.is_dir() {
        diagnostic = diagnostic.with_help("name the file to build, or write `main.dux` there");
    } else if let Some(name) = entry.file_name().and_then(|name| name.to_str()) {
        // A short name is one key away from everything else in the directory,
        // so a near thing is only worth saying when there is enough of it.
        if name.trim_end_matches(".dux").len() >= 4 {
            if let Some(meant) = similar_name(name, beside.iter().map(String::as_str)) {
                diagnostic = diagnostic.with_help(format!("`{meant}` is written where it looked"));
            }
        }
    }
    if !beside.is_empty() && beside.len() <= 8 {
        diagnostic = diagnostic.with_note(format!("the directory holds {}", beside.join(", ")));
    }
    diagnostic
}

/// Analyze a program whose entry text is already in hand — the editor's
/// unsaved buffer, say. The path still matters: it is where the build is
/// rooted, and so where the rest of the entry's package and every other
/// package is looked for; only the entry file's contents come from the caller
/// instead of the disk.
pub fn analyze_text(path: &Path, text: String) -> Result<Analyzed, Failure> {
    analyze_text_with(path, text, &[])
}

pub fn analyze_text_with(path: &Path, text: String, deps: &[PathBuf]) -> Result<Analyzed, Failure> {
    let path = &entry_file(path);
    let mut sources = SourceMap::new();
    let file = sources.add(path.display().to_string(), text);
    let mut diagnostics = Vec::new();
    let read = Build::read_the_roots(path, deps, &mut sources, &mut diagnostics);
    analyze_read(path, file, read, sources, diagnostics)
}

/// Parse the file that was named and everything its front end owes, from a walk
/// that is already done. `analyze_text_with` arrives here, and so does a build
/// that looked at what it remembered first and found nothing to remember (D56).
fn analyze_read(
    path: &Path,
    file: FileId,
    read: Read,
    sources: SourceMap,
    mut diagnostics: Vec<Diagnostic>,
) -> Result<Analyzed, Failure> {
    let mut program = parse_file(&sources, file, &mut diagnostics);
    // A parameter written `impl Trait` is the caller's type with a promise on
    // it, which is a bounded parameter by another name. Everything after this
    // line sees only the bounded parameter.
    program.name_the_anonymous();
    diagnostics.extend(lift_the_closures(&mut program));
    let highest = highest_closure(&program);
    name_type_and_report(read, path, file, program, highest, sources, diagnostics)
}

/// Group, import, type and report a program whose files are already read. The
/// entry's own parse happened where its text came to hand; nothing else happens
/// outside this function, so a build that remembers what it said about the same
/// text has nothing left to do (D56).
fn name_type_and_report(
    read: Read,
    path: &Path,
    file: FileId,
    mut program: Program,
    mut highest: usize,
    mut sources: SourceMap,
    mut diagnostics: Vec<Diagnostic>,
) -> Result<Analyzed, Failure> {
    // The file that was named is one file of a package. The rest of that
    // package is whatever else in the build wrote the same name, and every
    // package the build can see is read here, whether or not it is imported —
    // a directory `--deps` named keeps its complaints until something asks.
    let own = named_package(&program);
    let mut build = Build::group(read, &mut sources, &mut diagnostics);
    diagnostics.extend(build.merge_package(&own, &mut program, &mut highest));
    // The prelude is read into every program (DESIGN 3.1). Its declarations
    // arrive bare, not under a namespace: the prelude is not a place names
    // live in, it is the set of names every program starts with. Where it is
    // not there, the universe scope is what the program has, as it was.
    let prelude = read_prelude(
        &mut build,
        &mut sources,
        &mut program,
        &mut diagnostics,
        &mut highest,
    );
    // Every file belongs to a package, and a package's own files may name it
    // (D53). The package the program is built from sits at the top of the
    // program, so what its files name is not filed under a word at all.
    let mut reaches = Imports::default();
    reaches.home_of(file, &own, "");
    build.tell_names(&own, &mut reaches);
    // An import brings a package in beside the one that was named, and what it
    // brings is a namespace under the package's own word: `import std.math`
    // makes `math.sqrt` mean something, and `import std.math as m` says how
    // one file reaches it, not what the program calls it.
    let mut imported = load_packages(
        &mut build,
        &own,
        &mut sources,
        &mut program,
        &mut diagnostics,
        &mut highest,
        &mut reaches,
    );
    program.decls.append(&mut imported);
    // A `c_import { .. }` keeps its promise the slow way: the header is
    // read here, once, and the namespace fills with the Dux declarations
    // the mapping table writes. From this point the importer's output
    // travels the same road as any other module body, because it is.
    // Such a namespace is a header spoken in Dux, not a package: its word is
    // set aside, so the rule about package words does not speak over it.
    for decl in &program.decls {
        if let Decl::Namespace(namespace) = decl {
            if !namespace.setup.is_empty() {
                reaches.aside(&namespace.name.name);
            }
        }
    }
    let mut c_namespaces = Vec::new();
    let c_units = fill_c_modules(
        path,
        &mut sources,
        &mut program,
        &mut diagnostics,
        &mut c_namespaces,
    );
    if let Some((_, manifest)) = find_manifest(path) {
        for package in manifest.cdep_packages() {
            if let Err(diagnostic) = pkg_config(package, "cflags") {
                diagnostics.push(diagnostic);
            }
        }
    }
    let syntax_clean = diagnostics
        .iter()
        .all(|d| d.severity != Severity::Error || d.code == code::UNSUPPORTED_IN_BUILD);
    if syntax_clean {
        let resolved = dux_hir::resolve_imports(&mut program, &reaches);
        // A test file has no `main` of its own — the harness brings one — so
        // the missing entry point must not silence the type checker, which is
        // the same gate for `duxc test` as for `duxc build`.
        let names_clean = resolved
            .diagnostics
            .iter()
            .all(|d| d.severity != Severity::Error || d.code == code::NO_MAIN);
        diagnostics.extend(resolved.diagnostics);
        if names_clean {
            diagnostics.extend(dux_hir::check(&mut program));
        }
    }
    if let Some(prelude) = prelude {
        quiet_the_shadowed_prelude(&mut diagnostics, prelude);
        tell_the_stolen_name(&mut diagnostics, &program, prelude);
    }
    dux_diag::dedup(&mut diagnostics);
    dux_diag::order(&mut diagnostics);
    Ok(Analyzed {
        sources,
        file,
        program,
        diagnostics,
        c_units,
        c_namespaces,
    })
}

/// One file read, lexed and parsed. What the lexer and the parser say goes to
/// the caller's list; here it is kept back, because a package the build only
/// walked past has no business complaining.
fn parse_file(sources: &SourceMap, file: FileId, diagnostics: &mut Vec<Diagnostic>) -> Program {
    let lexed = dux_lexer::lex(sources, file);
    diagnostics.extend(lexed.diagnostics);
    let parsed = parse(sources, &lexed.tokens);
    diagnostics.extend(parsed.diagnostics);
    parsed.program
}

/// What the program's C imports saw, without compiling anything. The road
/// runs the same analysis the build runs; only the report differs.
pub fn cimports(path: &Path) -> Result<Vec<CNamespace>, Failure> {
    cimports_with(path, &[])
}

pub fn cimports_with(path: &Path, deps: &[PathBuf]) -> Result<Vec<CNamespace>, Failure> {
    Ok(analyze_with(path, deps)?.c_namespaces)
}

/// The package a program belongs to: the name its header wrote, or `main`.
pub fn entry_package(program: &Program) -> &str {
    program
        .package
        .as_ref()
        .map(|name| name.name.as_str())
        .unwrap_or(DEFAULT_PACKAGE)
}

/// A `fn` written where a value goes becomes a function of the scope that
/// wrote it, and the literal becomes `&` its name. What cannot make that
/// journey — a closure reading a name of the function writing it, since a
/// bare address carries nothing — is told once, where the name was read.
fn lift_the_closures(program: &mut dux_ast::Program) -> Vec<Diagnostic> {
    program
        .lift_closures()
        .into_iter()
        .map(the_one_that_cannot_travel)
        .collect()
}

/// As `lift_the_closures`, for a file read into a program that is already
/// carrying lifted closures of its own: the names must not meet twice, so the
/// numbering starts where that program left off.
fn lift_the_closures_from(first: usize, program: &mut dux_ast::Program) -> Vec<Diagnostic> {
    program
        .lift_closures_from(first)
        .into_iter()
        .map(the_one_that_cannot_travel)
        .collect()
}

fn the_one_that_cannot_travel(capture: dux_ast::closures::Capture) -> Diagnostic {
    Diagnostic::error(
        code::CLOSURE_CAPTURE,
        format!(
            "`{}` belongs to the function that writes this closure",
            capture.name
        ),
    )
    .with_span(capture.span)
    .with_help("a `fn` value is an address and carries nothing: pass it as a parameter")
}

/// The largest `closure$N` a program already holds, at any depth.
fn highest_closure(program: &dux_ast::Program) -> usize {
    fn scan(decls: &[dux_ast::Decl], highest: &mut usize) {
        for decl in decls {
            match decl {
                dux_ast::Decl::Fn(function) => {
                    if let Some(number) = function.name.name.strip_prefix("closure$") {
                        if let Ok(number) = number.parse() {
                            *highest = (*highest).max(number);
                        }
                    }
                }
                dux_ast::Decl::Namespace(namespace) => scan(&namespace.decls, highest),
                _ => {}
            }
        }
    }
    let mut highest = 0;
    scan(&program.decls, &mut highest);
    highest
}

/// The prelude, spliced in as though it were written above every program's own
/// declarations. It travels inside this binary, so every program has one.
fn read_prelude(
    build: &mut Build,
    sources: &mut SourceMap,
    program: &mut Program,
    diagnostics: &mut Vec<Diagnostic>,
    highest: &mut usize,
) -> Option<FileId> {
    let mut package = build.read(PRELUDE, sources, diagnostics)?;
    let prelude = package.files.first()?.file;
    for file in &mut package.files {
        file.merge(program, highest, diagnostics);
    }
    Some(prelude)
}

/// A name the program declares over one the prelude declares makes every
/// `impl` in the prelude a complaint about the program's trait. The collision
/// is the story, and it is told where the program wrote the name; the
/// prelude's confusion after it is not told twenty times.
fn quiet_the_shadowed_prelude(diagnostics: &mut Vec<Diagnostic>, prelude: FileId) {
    let collides = diagnostics.iter().any(|diagnostic| {
        diagnostic.severity == Severity::Error
            && diagnostic.code == code::DUPLICATE_DEFINITION
            && written_in(diagnostic, prelude)
    });
    if !collides {
        return;
    }
    diagnostics.retain(|diagnostic| {
        diagnostic.code == code::DUPLICATE_DEFINITION || !written_in(diagnostic, prelude)
    });
    // The collision is told once, from the side of the program that can walk
    // to it; the same collision read from inside the prelude is dropped.
    let mut told: Vec<String> = Vec::new();
    for diagnostic in diagnostics.iter_mut() {
        if diagnostic.code != code::DUPLICATE_DEFINITION {
            continue;
        }
        let Some(at) = diagnostic.span else {
            continue;
        };
        let Some(written) = diagnostic
            .related
            .iter()
            .find(|(span, _)| span.file != prelude)
            .map(|(span, _)| *span)
        else {
            continue;
        };
        if at.file != prelude {
            continue;
        }
        let name = diagnostic
            .message
            .split('`')
            .nth(1)
            .unwrap_or("a name")
            .to_string();
        told.push(diagnostic.message.clone());
        diagnostic.message = format!("`{name}` is already a name every program starts with");
        diagnostic.span = Some(written);
        diagnostic.label = Some("the program declares this name".to_string());
        diagnostic.related = vec![(at, "the prelude declares the same name".to_string())];
        diagnostic.help = Some(
            "a name the prelude declares is already there in every program: write yours under another name"
                .to_string(),
        );
        diagnostic.note = None;
    }
    diagnostics.retain(|diagnostic| {
        !(diagnostic.code == code::DUPLICATE_DEFINITION
            && diagnostic.span.is_some_and(|span| span.file == prelude)
            && told.contains(&diagnostic.message))
    });
}

/// A program may write `make`, `hash` or `println` for its own work; those are
/// the universe's names, and the program's writing of one wins. The prelude is
/// written in those names too, so its bodies then reach the program's thing and
/// complain in a file the program did not write. The complaint stays — the
/// mismatch is real — but it says which name was taken.
fn tell_the_stolen_name(
    diagnostics: &mut Vec<Diagnostic>,
    program: &dux_ast::Program,
    prelude: FileId,
) {
    let mut stolen: Vec<String> = program
        .scoped()
        .into_iter()
        .filter(|scoped| scoped.home.is_empty() && scoped.decl.span().file != prelude)
        .filter_map(|scoped| scoped.decl.name().map(|name| name.name.clone()))
        .filter(|name| dux_hir::UNIVERSE.contains(&name.as_str()))
        .collect();
    stolen.sort();
    stolen.dedup();
    if stolen.is_empty() {
        return;
    }
    let named = stolen
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ");
    for scoped in program.scoped() {
        let bare = scoped.home.is_empty() && scoped.decl.span().file != prelude;
        let taken = scoped
            .decl
            .name()
            .is_some_and(|name| stolen.iter().any(|stolen| stolen == &name.name));
        if !bare || !taken {
            continue;
        }
        let name = scoped.decl.name().expect("checked just above").name.clone();
        diagnostics.push(
            Diagnostic::warning(
                code::DUPLICATE_DEFINITION,
                format!("`{name}` is a name every program starts with"),
            )
            .with_span(scoped.decl.span())
            .with_label("the program declares this name too")
            .with_note("a call written without a namespace now reaches the program's own name")
            .with_help("write yours under another name"),
        );
    }
    let blamed = format!(
        "the program declares {named}, and the prelude calls that name for its own work: \
         the program's is the one its calls reach"
    );
    for diagnostic in diagnostics.iter_mut() {
        let Some(at) = diagnostic.span else { continue };
        if at.file != prelude {
            continue;
        }
        // The prelude tripped over something the program owns. The line worth
        // showing is the declaration the program wrote, not the prelude's.
        let written = diagnostic
            .related
            .iter()
            .position(|(span, _)| span.file != prelude)
            .map(|index| diagnostic.related.remove(index));
        if let Some((place, said)) = written {
            let seen = diagnostic
                .label
                .take()
                .unwrap_or_else(|| "the prelude reaches here".to_string());
            diagnostic.related.push((at, seen));
            diagnostic.span = Some(place);
            diagnostic.label = Some(said);
        }
        diagnostic.help = Some(blamed.clone());
    }
}

/// Whether a diagnostic points at a file, either at once or through a span
/// shown with it.
fn written_in(diagnostic: &Diagnostic, file: FileId) -> bool {
    diagnostic.span.is_some_and(|span| span.file == file)
        || diagnostic.related.iter().any(|(span, _)| span.file == file)
}

/// Where a build looks for packages: the directory it is rooted at — the
/// directory that was named, or the directory of the file that was named —
/// then every directory `--deps` named and every `[deps]` directory the nearest
/// `dux.mod` names. Nothing above the root is looked at: a build sees its own
/// directory tree, plus what it was told about. Where a file sits answers
/// nothing; a package's name answers an import.
pub fn package_roots(entry: &Path, deps: &[PathBuf]) -> Vec<PathBuf> {
    let home = match entry.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let mut roots: Vec<PathBuf> = vec![same_place(&home)];
    let here = std::env::current_dir().unwrap_or_default();
    for root in deps {
        let root = if root.is_absolute() {
            root.clone()
        } else {
            here.join(root)
        };
        let root = same_place(&root);
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    if let Some((at, manifest)) = find_manifest(entry) {
        let home = at.parent().unwrap_or(Path::new("."));
        for root in manifest.dep_roots(home) {
            let root = same_place(&root);
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    roots
}

/// One directory, by the one name the filesystem gives it. `--deps .` over the
/// directory the program already lives in is the same root spelled twice, and a
/// build that read it twice would report the program's own names as duplicates.
fn same_place(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// The standard library root the environment names, if it names one. It is how
/// a standard library under development is tried out against a compiler that
/// already carries one, and the packages it holds answer before the carried
/// ones of the same name.
fn library_root() -> Option<PathBuf> {
    std::env::var_os("DUX_STDLIB").map(|root| same_place(Path::new(&root)))
}

/// A program may be named by its file or by its directory; a directory is
/// entered through `main.dux`.
fn entry_file(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.join("main.dux")
    } else {
        path.to_path_buf()
    }
}

/// The package every program is read on top of.
const PRELUDE: &str = "std.prelude";

/// The package a file belongs to when its header wrote no name.
const DEFAULT_PACKAGE: &str = "main";

/// The name space the standard library's own. A program that wrote
/// `package std.strings` would answer its own import and leave behind the
/// library this binary carries, which is a mistake nobody would ever see.
fn reserved(name: &str) -> bool {
    name == "std" || name.starts_with("std.")
}

/// The name a file's header wrote, or `main` when it wrote no header.
fn named_package(program: &Program) -> String {
    program
        .package
        .as_ref()
        .map(|name| name.name.clone())
        .unwrap_or_else(|| DEFAULT_PACKAGE.to_string())
}

/// Why a package written outside the standard library is refused. The name is
/// the standard library's to give, and a build that let a program take it would
/// compile two answers to the same import.
fn reserved_package(name: &str, span: Span) -> Diagnostic {
    Diagnostic::error(
        code::UNDECLARED,
        format!("`{name}` is a name the standard library owns"),
    )
    .with_span(span)
    .with_label("this file wrote that package name")
    .with_help("only the standard library writes names under `std`. write yours under another")
}

/// A file that has been read and numbered, and is waiting to be parsed.
struct Waiting {
    file: FileId,
    /// The file sits under the standard library this build reads, so it takes
    /// the place of the same package written into the compiler.
    own_library: bool,
    /// The file sits under the build's own directory, so what it says is said
    /// now rather than kept until something imports it.
    beside: bool,
}

/// What a walk of the roots found: every file, read and numbered, and the
/// places it was found under. A build that remembers what it said last time
/// needs nothing past here.
struct Read {
    roots: Vec<PathBuf>,
    waiting: Vec<Waiting>,
}

/// One file of a package, read and parsed.
#[derive(Clone)]
struct Parsed {
    /// The file's place in this build's sources, which is what a diagnostic
    /// renders a span from.
    file: FileId,
    program: Program,
}

impl Parsed {
    /// Add this file's declarations to the program its package is making. Its
    /// closures carry on the numbering that program has reached, so two files
    /// of one package never make two `closure$1`s.
    fn merge(
        &mut self,
        into: &mut Program,
        highest: &mut usize,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for capture in self.program.lift_closures_from(*highest) {
            diagnostics.push(the_one_that_cannot_travel(capture));
        }
        *highest = (*highest).max(highest_closure(&self.program));
        into.imports.extend(self.program.imports.drain(..));
        into.decls.extend(self.program.decls.drain(..));
    }
}

/// Every file that wrote one package's name. A package is a name, not a
/// directory: the files that wrote it are the package, wherever they sit.
#[derive(Clone, Default)]
struct Package {
    files: Vec<Parsed>,
    /// What the file itself said — the lexer's and the parser's own words. A
    /// directory `--deps` named is only this build's business once something
    /// imports what it holds, so those words wait here until then.
    pending: Vec<Diagnostic>,
}

/// Everything a build may import: the packages written under its roots, and the
/// standard library written into this binary.
struct Build {
    /// Read off disk, by the name their headers wrote.
    written: BTreeMap<String, Package>,
    /// The standard library this binary carries, by package name. A package of
    /// the same name in `$DUX_STDLIB` takes the place out of here.
    carries: BTreeMap<&'static str, (&'static str, &'static str)>,
    /// The directories the build walked, for the times a package is not there
    /// and the writer wants to know where it was looked for.
    roots: Vec<PathBuf>,
}

impl Build {
    /// What each file of this build belongs to. A package's own files may name
    /// it (D53), and every package read off disk arrives as a namespace under
    /// its own word — except the package the program is built from, whose
    /// declarations are the top of the program and are filed under nothing.
    fn tell_names(&self, own: &str, reaches: &mut Imports) {
        let carried = self.carries.keys().copied();
        for package in self.written.keys().map(String::as_str).chain(carried) {
            reaches.hold(package);
        }
        for (package, read) in &self.written {
            let filed_under = if package == own {
                ""
            } else {
                dux_ast::own_word(package)
            };
            for file in &read.files {
                reaches.home_of(file.file, package, filed_under);
            }
        }
    }

    fn with_standard_library(roots: Vec<PathBuf>) -> Build {
        let carries = dux_std::packages()
            .into_iter()
            .map(|package| (package.name, (package.shown, package.source)))
            .collect();
        Build {
            written: BTreeMap::new(),
            carries,
            roots,
        }
    }

    /// Read every file the roots hold, and number it in walk order. Nothing is
    /// parsed here: a build that remembers what it said the last time it read
    /// this text stops at this line (D56).
    fn read_the_roots(
        entry: &Path,
        deps: &[PathBuf],
        sources: &mut SourceMap,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Read {
        let roots = package_roots(entry, deps);
        let home = roots.first().expect("a build is rooted somewhere").clone();
        let library = library_root();
        let mut files: Vec<PathBuf> = Vec::new();
        for root in &roots {
            collect_dux_files(root, &mut files);
        }
        if let Some(library) = &library {
            collect_dux_files(library, &mut files);
        }
        files.sort();
        files.dedup();
        // The walk order decides what number a file gets and the order its
        // complaints are reported in, so every file is read and numbered
        // before a thread starts. What the threads do is the parse, and a parse
        // looks at nothing but its own text (D56).
        let mut waiting: Vec<Waiting> = Vec::new();
        for path in files {
            if same_file(&path, entry) {
                continue;
            }
            let shown = path.display().to_string();
            let Ok(text) = std::fs::read_to_string(&path) else {
                diagnostics.push(Diagnostic::error(
                    code::SOURCE_IO,
                    format!("cannot read {shown}"),
                ));
                continue;
            };
            let own_library = library.as_ref().is_some_and(|root| path.starts_with(root));
            // A file under the build's own directory is the build's own
            // business whether or not anything imports it: a program should
            // hear about what sits beside it. A directory `--deps` named keeps
            // its complaints until something asks for what it holds.
            let beside = path.starts_with(&home);
            let file = sources.add(shown, text);
            waiting.push(Waiting {
                file,
                own_library,
                beside,
            });
        }
        Read { roots, waiting }
    }

    /// Parse what the walk read, on as many threads as there are files, and
    /// group it by the package each file wrote.
    fn group(read: Read, sources: &mut SourceMap, diagnostics: &mut Vec<Diagnostic>) -> Build {
        let Read { roots, waiting } = read;
        let mut build = Build::with_standard_library(roots);
        let numbered = &*sources;
        let parsed: Vec<(Program, Vec<Diagnostic>)> = waiting
            .par_iter()
            .map(|job| {
                let mut kept = Vec::new();
                let program = parse_file(numbered, job.file, &mut kept);
                (program, kept)
            })
            .collect();
        // Joined in walk order, so which thread finished first cannot reach
        // the report.
        for (job, (program, mut kept)) in waiting.into_iter().zip(parsed) {
            let name = named_package(&program);
            let wrote = program
                .package
                .as_ref()
                .map(|name| name.span)
                .unwrap_or(Span::new(job.file, 0, 0));
            if job.own_library {
                build.carries.remove(name.as_str());
            } else if reserved(&name) || build.carries.contains_key(name.as_str()) {
                kept.push(reserved_package(&name, wrote));
            }
            let package = build.written.entry(name).or_default();
            if job.beside {
                diagnostics.extend(kept);
            } else {
                package.pending.extend(kept);
            }
            package.files.push(Parsed {
                file: job.file,
                program,
            });
        }
        build
    }

    /// The package an import names: the files that wrote its name, or the one
    /// this binary's standard library carries.
    ///
    /// The declarations travel here, they are not copied. A build that reaches a
    /// hundred and fifty packages of somebody else's code has no use for a
    /// second copy of every body in them, and a package is read once — the
    /// arrivals map in `load_packages` is what says so. What stays behind is
    /// what the rest of the build asks a package for: which files it holds, and
    /// what those files said.
    fn read(
        &mut self,
        name: &str,
        sources: &mut SourceMap,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<Package> {
        if let Some(package) = self.written.get_mut(name) {
            let mut files = Vec::new();
            for read in package.files.iter_mut() {
                files.push(Parsed {
                    file: read.file,
                    program: Program {
                        decls: std::mem::take(&mut read.program.decls),
                        package: read.program.package.clone(),
                        imports: read.program.imports.clone(),
                    },
                });
            }
            return Some(Package {
                files,
                pending: std::mem::take(&mut package.pending),
            });
        }
        let (shown, text) = *self.carries.get(name)?;
        let mut kept = Vec::new();
        let file = sources.add(shown.to_string(), text.to_string());
        let program = parse_file(sources, file, &mut kept);
        if !kept.is_empty() {
            // A standard library file this build cannot read is the compiler's
            // own bug, not the program's.
            diagnostics.extend(kept);
        }
        Some(Package {
            files: vec![Parsed { file, program }],
            pending: Vec::new(),
        })
    }

    /// Every package name the build knows, which is what a writer who guessed
    /// an import's name is offered.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.written.keys().cloned().collect();
        names.extend(self.carries.keys().map(|name| name.to_string()));
        names.sort();
        names
    }

    /// Bring the rest of a package — every file that wrote its name but the one
    /// that was named — into the program the build is making, and say what
    /// those files said.
    fn merge_package(
        &self,
        name: &str,
        program: &mut Program,
        highest: &mut usize,
    ) -> Vec<Diagnostic> {
        let Some(package) = self.written.get(name) else {
            return Vec::new();
        };
        let mut diagnostics = package.pending.clone();
        let mut files = package.files.clone();
        for file in &mut files {
            if file.program.decls.is_empty() && file.program.imports.is_empty() {
                continue;
            }
            file.merge(program, highest, &mut diagnostics);
        }
        diagnostics
    }
}

/// Every `.dux` under a directory. A dot directory is somebody else's
/// business — the build cache, the checkout — and `target` is where the
/// toolchain's own scratch work lands, none of it anybody's program.
fn collect_dux_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(reading) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in reading.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with('.') && name != "target" {
                collect_dux_files(&path, found);
            }
            continue;
        }
        if path.extension().is_some_and(|end| end == "dux") {
            found.push(path);
        }
    }
}

/// The same place reached by two different paths, which is how a root and a
/// `--deps` directory can name one file twice, and how `app.dux` written
/// beside the current directory is found where `./app.dux` would look.
fn same_file(one: &Path, other: &Path) -> bool {
    fn real(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path))
    }
    real(one) == real(other)
}

/// The package every import names, and every package those import, each one
/// arrived as the namespace the import wrote. A package two files import is
/// read once, which is also what stops a cycle; a package reached under two
/// words arrives once and both words reach it. Two packages whose names end
/// alike answer to one word, and an import that wrote another word for one of
/// them is how they are told apart: that package arrives under the word its
/// imports wrote, and every file reaches it there.
fn load_packages(
    build: &mut Build,
    entry: &str,
    sources: &mut SourceMap,
    program: &mut Program,
    diagnostics: &mut Vec<Diagnostic>,
    highest: &mut usize,
    reaches: &mut Imports,
) -> Vec<Decl> {
    let mut queue: VecDeque<(Import, String)> = program
        .imports
        .iter()
        .cloned()
        .map(|import| (import, entry.to_string()))
        .collect();
    struct Arrival {
        bindings: BTreeMap<String, Span>,
        first: (String, Span),
        decls: Vec<Decl>,
        rooms: Vec<FileId>,
        read: bool,
    }
    let mut arrivals: BTreeMap<String, Arrival> = BTreeMap::new();
    let mut missing: HashSet<String> = HashSet::new();
    while let Some((import, importer)) = queue.pop_front() {
        if import.package == importer {
            diagnostics.push(
                Diagnostic::error(
                    code::UNDECLARED,
                    format!("`{}` imports itself", import.package),
                )
                .with_span(import.span)
                .with_help("a package's files already see each other's names"),
            );
            continue;
        }
        let binding = import.binding().to_string();
        // The word belongs to the file that wrote it, and the package it
        // stands for is one this build holds, which is what tells a package
        // the file never imported from a name that answers nothing.
        reaches.write(import.span.file, &binding, &import.package);
        let arrival = arrivals
            .entry(import.package.clone())
            .or_insert_with(|| Arrival {
                bindings: BTreeMap::new(),
                first: (binding.clone(), import.span),
                decls: Vec::new(),
                rooms: Vec::new(),
                read: false,
            });
        arrival.bindings.entry(binding).or_insert(import.span);
        if arrival.read || missing.contains(&import.package) {
            continue;
        }
        let Some(mut package) = build.read(&import.package, sources, diagnostics) else {
            missing.insert(import.package.clone());
            diagnostics.push(missing_package(build, &import));
            continue;
        };
        arrival.read = true;
        diagnostics.extend(package.pending.drain(..));
        reaches.hold(&import.package);
        for file in &mut package.files {
            arrival.rooms.push(file.file);
            diagnostics.extend(lift_the_closures_from(*highest, &mut file.program));
            *highest = (*highest).max(highest_closure(&file.program));
            for nested in file.program.imports.iter().cloned() {
                queue.push_back((nested, import.package.clone()));
            }
            arrival.decls.append(&mut file.program.decls);
        }
    }
    // Every package arrives under its own word, once however many files
    // reached it and however they wrote the word. Two packages whose names
    // end alike answer to one word, and the word an import wrote for one of
    // them is what tells them apart: it arrives under the word its imports
    // wrote, and every file reaches it there. A package every file reached
    // under its own word keeps that word, and two such packages have no word
    // between them — that is what they were not told.
    let mut answer: BTreeMap<String, String> = BTreeMap::new();
    let mut ending: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (package, arrived) in arrivals.iter().filter(|(_, arrival)| arrival.read) {
        let _ = arrived;
        ending
            .entry(dux_ast::own_word(package).to_string())
            .or_default()
            .push(package.clone());
    }
    for (word, group) in ending {
        if group.len() == 1 {
            answer.insert(group[0].clone(), word);
            continue;
        }
        let mut claimants: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for package in group {
            let bindings = &arrivals[&package].bindings;
            let claim = if bindings.contains_key(&word) {
                word.clone()
            } else {
                if bindings.len() > 1 {
                    let mut wrote = bindings.iter();
                    let (one, at_one) = wrote.next().expect("a package reached, reached somewhere");
                    let (two, at_two) = wrote.next().expect("two words were written");
                    diagnostics.push(
                        Diagnostic::error(
                            code::DUPLICATE_DEFINITION,
                            format!("`{package}` is reached under `{one}` and `{two}`"),
                        )
                        .with_span(*at_two)
                        .with_label("this file wrote another word for it")
                        .with_related(*at_one, "the first word was written here")
                        .with_help(
                            "a package that shares its word with another must be reached \
                             under one word in every file",
                        ),
                    );
                }
                bindings
                    .keys()
                    .next()
                    .cloned()
                    .unwrap_or_else(|| word.clone())
            };
            claimants.entry(claim).or_default().push(package);
        }
        for (claim, wanted) in claimants {
            if wanted.len() == 1 {
                answer.insert(wanted[0].clone(), claim);
                continue;
            }
            let (first, _) = wanted.split_first().expect("two packages wanted a word");
            let first_span = arrivals[first]
                .bindings
                .get(&claim)
                .copied()
                .unwrap_or(arrivals[first].first.1);
            for package in wanted[1..].iter() {
                diagnostics.push(
                    Diagnostic::error(
                        code::DUPLICATE_DEFINITION,
                        format!("two packages answer to `{claim}`"),
                    )
                    .with_span(
                        arrivals[package]
                            .bindings
                            .get(&claim)
                            .copied()
                            .unwrap_or(arrivals[package].first.1),
                    )
                    .with_label(format!("`{package}` reaches here under `{claim}`"))
                    .with_related(first_span, format!("`{first}` was imported here first"))
                    .with_help("write one of them under another word with `import .. as name`"),
                );
            }
        }
    }
    let mut namespaces = Vec::new();
    for (package, arrival) in arrivals.iter_mut().filter(|(_, arrival)| arrival.read) {
        let Some(word) = answer.get(package) else {
            continue;
        };
        reaches.filed_as(package, word);
        for file in &arrival.rooms {
            reaches.home_of(*file, package, word);
        }
        namespaces.push(Decl::Namespace(NamespaceDecl {
            setup: Vec::new(),
            private: false,
            name: Ident {
                name: word.clone(),
                span: arrival.first.1,
            },
            decls: std::mem::take(&mut arrival.decls),
            span: arrival.first.1,
        }));
    }
    namespaces
}

/// An import that answered nothing. A name under `std` is this compiler's own
/// standard library arriving a piece at a time, so what is not there yet is a
/// milestone gap, not a verdict on the program; any other name is the
/// program's, and the packages the build does know are worth listing.
fn missing_package(build: &Build, import: &Import) -> Diagnostic {
    if reserved(&import.package) {
        return Diagnostic::error(
            code::UNSUPPORTED_IN_BUILD,
            format!(
                "the standard library does not ship `{}` in this build yet",
                import.package
            ),
        )
        .with_span(import.span);
    }
    let names = build.names();
    let mut diagnostic = Diagnostic::error(
        code::UNDECLARED,
        format!("there is no package `{}`", import.package),
    )
    .with_span(import.span);
    let near: Vec<&String> = names
        .iter()
        .filter(|name| {
            name.starts_with(&format!("{}.", import.package))
                || name.ends_with(&format!(".{}", import.package))
        })
        .collect();
    if !near.is_empty() {
        let said = near
            .iter()
            .take(3)
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        diagnostic = diagnostic.with_help(format!(
            "write the whole package name in the import. this build has {said}"
        ));
    } else {
        let said = names
            .iter()
            .take(8)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        diagnostic = diagnostic.with_note(format!("the packages this build can see: {said}"));
    }
    diagnostic.with_note(format!(
        "it looked in: {}",
        build
            .roots
            .iter()
            .map(|root| root.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

#[derive(Debug)]
pub struct FormattedFile {
    pub original: String,
    pub text: String,
    /// Comments the printer had nowhere to put. A file with any of these is
    /// left exactly as it was found: a formatter that moves a comment to a
    /// place nobody wrote it is no better than one that drops it.
    pub lost: Vec<dux_source::Span>,
}

pub fn format_text(name: &str, text: &str) -> Result<Formatted, Failure> {
    let mut sources = SourceMap::new();
    let file = sources.add(name, text);
    let lexed = dux_lexer::lex(&sources, file);
    let mut diagnostics = lexed.diagnostics;
    let parsed = parse(&sources, &lexed.tokens);
    diagnostics.extend(parsed.diagnostics);
    if dux_diag::has_errors(&diagnostics) {
        return Err(Failure {
            sources,
            diagnostics,
        });
    }
    Ok(dux_ast::fmt::format(&parsed.program, &lexed.comments, text))
}

pub use dux_ast::fmt::Formatted;

pub fn format_path(path: &std::path::Path) -> Result<FormattedFile, Failure> {
    let original = std::fs::read_to_string(path).map_err(|e| {
        Failure::bare(vec![Diagnostic::error(
            code::SOURCE_IO,
            format!("cannot read {}: {e}", path.display()),
        )])
    })?;
    let formatted = format_text(&path.display().to_string(), &original)?;
    Ok(FormattedFile {
        original,
        text: formatted.text,
        lost: formatted.lost,
    })
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Emit {
    Execute,
    Object,
    LlvmIr,
    Ast,
}

pub struct BuildRequest<'a> {
    pub source: &'a std::path::Path,
    /// Directories to scan for packages besides the one the build is rooted
    /// at. Each is walked whole, exactly as the root is.
    pub deps: Vec<std::path::PathBuf>,
    pub out_dir: std::path::PathBuf,
    pub emit: Emit,
    pub opt_level: OptLevel,
    pub bounds_check: BoundsCheck,
    /// Build for a machine other than this one. The object file and the
    /// link both answer to this triple; the host answers to none.
    pub target: Option<String>,
}

#[derive(Debug)]
pub struct BuiltArtifact {
    pub object: std::path::PathBuf,
    pub executable: std::path::PathBuf,
    /// Whether this build kept the object and executable an earlier build of
    /// the same question wrote, instead of writing them again.
    pub reused: bool,
    /// The module as text, for `--emit=llvm-ir`. A build that reused the object
    /// it wrote before has no module in hand and says nothing here.
    pub ir: String,
    pub data_layout: String,
}

/// Ask what the front end says about a program. When nothing it reads has
/// changed since it said it, the answer is the same words, read back out of the
/// cache directory; when something has, the front end runs and what it says is
/// written down for the next time (D56).
///
/// What a front end reads is the text under the roots it walks, the manifest it
/// finds, and the standard library the compiler carries — all of which this
/// measure covers. A `c_import` adds a header it cannot see and a `[cdeps]`
/// adds whatever `pkg-config` answers for it, so a program that names either is
/// answered afresh every time. Being slow beats being wrong.
pub fn say_about(entry: &Path, deps: &[PathBuf], out_dir: &Path, verb: &str) -> Saying {
    let path = entry_file(entry);
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            let failure = Failure::bare(vec![cannot_read(entry, &path, error)]);
            return Saying::of(
                &failure.sources,
                &failure.diagnostics,
                DEFAULT_PACKAGE,
                0,
                Vec::new(),
                String::new(),
                out_dir,
            );
        }
    };
    let mut sources = SourceMap::new();
    let file = sources.add(shown, text);
    let mut walked = Vec::new();
    let read = Build::read_the_roots(&path, deps, &mut sources, &mut walked);
    let manifest = find_manifest(&path);
    let measure = Saying::measure(
        &sources,
        &path,
        deps,
        verb,
        manifest.as_ref().map(|(at, _)| at.as_path()),
    );
    let at = Saying::file_in(out_dir, &output_stem(entry), verb);
    let beyond_reach = sources
        .files()
        .any(|one| sources.text_of(one).contains("c_import"))
        || manifest.is_some_and(|(_, manifest)| !manifest.cdeps.is_empty());
    if !beyond_reach {
        if let Some(remembered) = Saying::read(&at, &measure, out_dir) {
            return remembered;
        }
    }
    let (said, worth_remembering) = match analyze_read(&path, file, read, sources, walked) {
        Ok(analyzed) => {
            let worth = analyzed.c_units.is_empty();
            (
                Saying::of(
                    &analyzed.sources,
                    &analyzed.diagnostics,
                    entry_package(&analyzed.program),
                    analyzed.program.functions().count(),
                    libraries(&analyzed.program, entry),
                    measure,
                    out_dir,
                ),
                worth,
            )
        }
        Err(failure) => (
            Saying::of(
                &failure.sources,
                &failure.diagnostics,
                DEFAULT_PACKAGE,
                0,
                Vec::new(),
                measure,
                out_dir,
            ),
            true,
        ),
    };
    if worth_remembering && !beyond_reach {
        said.store(&at);
    }
    said
}

/// Read a program, or say why it cannot be read. Every build starts here, and
/// a build that reuses what it built last time goes no further into this file.
fn read_the_program(request: &BuildRequest) -> Result<Analyzed, Failure> {
    let analyzed = analyze_with(request.source, &request.deps)?;
    if analyzed.has_errors() {
        return Err(Failure {
            sources: analyzed.sources,
            diagnostics: analyzed.diagnostics,
        });
    }
    Ok(analyzed)
}

/// What this build promises about the machine code it writes. An answer here is
/// the whole of what the code generator is told, which makes it the half of the
/// key that is not the program's text.
fn promises(analyzed: &Analyzed, request: &BuildRequest) -> Result<Options, Vec<Diagnostic>> {
    if let Some(triple) = &request.target {
        let host = dux_codegen::host_triple();
        if triple != &host && request.opt_level == dux_codegen::OptLevel::None {
            return Err(vec![Diagnostic::error(
                code::UNSUPPORTED_IN_BUILD,
                format!("the debug runtime (guard pages, poison, `mmap`) belongs to `{host}`, not to `{triple}`"),
            )
            .with_note("cross builds go `--release`: the release runtime asks the target only for `malloc` and `printf`")]);
        }
    }
    build_options(analyzed, request)
}

/// Lower the program and write its object. The report of a build that could not
/// do that belongs to the program, so the caller hands it the source.
fn write_the_program(
    sources: &dux_source::SourceMap,
    program: &mut Program,
    options: &Options,
    request: &BuildRequest,
    stem: &str,
) -> Result<BuiltArtifact, Failure> {
    let module = CompiledModule::build_with_line_tables(program, options.clone(), sources)
        .map_err(|diagnostics| Failure {
            sources: sources.clone(),
            diagnostics,
        })?;
    package(&module, request, stem)
}

/// A warning earns its keep only if the program hears it on a build that went
/// well; on one that failed, the report carries it anyway.
fn tell_the_warnings(analyzed: &Analyzed) {
    let warnings: Vec<Diagnostic> = analyzed
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .cloned()
        .collect();
    if !warnings.is_empty() {
        report(&analyzed.sources, &warnings, &mut std::io::stderr());
    }
}

/// Lower the program a test run is entered from, which holds no `main`: every
/// test, and one entry the build wrote for each of them (D57).
/// The promises a build makes about the code it writes, as the code generator
/// wants them.
fn build_options(analyzed: &Analyzed, request: &BuildRequest) -> Result<Options, Vec<Diagnostic>> {
    let bitcode = build_c_bitcode(
        &analyzed.c_units,
        &request.out_dir,
        request.target.as_deref(),
    )
    .map_err(|f| f.diagnostics)?;
    Ok(Options {
        debug_allocator: request.opt_level == dux_codegen::OptLevel::None,
        bounds_checks: request
            .bounds_check
            .enabled(request.opt_level == dux_codegen::OptLevel::None),
        opt_level: request.opt_level,
        bitcode,
        target: request.target.clone(),
        keep: Vec::new(),
        harness: Vec::new(),
    })
}

/// The options an entry object needs, which are only the machine it is built
/// for. The debug allocator and the bounds checks belong to the program, and
/// the program lives in the object the entry is linked beside.
fn entry_options(request: &BuildRequest) -> Options {
    Options {
        opt_level: request.opt_level,
        target: request.target.clone(),
        ..Options::default()
    }
}

/// Write a module's object file and name the executable that will carry it.
fn package(
    module: &CompiledModule,
    request: &BuildRequest,
    stem: &str,
) -> Result<BuiltArtifact, Failure> {
    std::fs::create_dir_all(&request.out_dir).map_err(|e| {
        Failure::bare(vec![Diagnostic::error(
            code::SOURCE_IO,
            format!("cannot create {}: {e}", request.out_dir.display()),
        )])
    })?;
    let object = request.out_dir.join(format!("{stem}.o"));
    let executable = request.out_dir.join(stem);
    module
        .write_object(&object)
        .map_err(|e| Failure::bare(vec![e.to_diagnostic()]))?;
    Ok(BuiltArtifact {
        object,
        executable,
        reused: false,
        ir: module.ir_text(),
        data_layout: module.data_layout(),
    })
}

pub fn build(
    request: &BuildRequest,
    out_override: Option<&std::path::Path>,
) -> Result<BuiltArtifact, Failure> {
    if request.emit == Emit::Ast {
        return emit_ast(request, out_override);
    }
    let mut analyzed = read_the_program(request)?;
    let stem = output_stem(request.source);
    let options = match promises(&analyzed, request) {
        Ok(options) => options,
        Err(diagnostics) => {
            return Err(Failure {
                sources: analyzed.sources,
                diagnostics,
            })
        }
    };
    let link_line = libraries(&analyzed.program, request.source);
    let key = BuildKey::of(
        &analyzed.sources,
        request.source,
        &request.out_dir,
        &options,
        &linker_command(),
        &link_line,
    );
    let key_file = key.file_in(&stem);
    if request.emit == Emit::Execute && key.is_the_answer_already(&key_file) {
        let object = request.out_dir.join(format!("{stem}.o"));
        let executable = request.out_dir.join(&stem);
        if object.is_file() && executable.is_file() {
            tell_the_warnings(&analyzed);
            let artifact = BuiltArtifact {
                object,
                executable,
                reused: true,
                ir: String::new(),
                data_layout: String::new(),
            };
            if let Some(path) = out_override {
                std::fs::copy(&artifact.executable, path).map_err(|e| io_failure(path, e))?;
            }
            return Ok(artifact);
        }
    }
    let artifact = write_the_program(
        &analyzed.sources,
        &mut analyzed.program,
        &options,
        request,
        &stem,
    )?;
    tell_the_warnings(&analyzed);
    match request.emit {
        Emit::LlvmIr => {
            let path = out_override
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| artifact.object.with_extension("ll"));
            write_file(&path, artifact.ir.as_bytes())?;
        }
        Emit::Object => {
            if let Some(path) = out_override {
                std::fs::copy(&artifact.object, path).map_err(|e| io_failure(path, e))?;
            }
        }
        Emit::Execute => {
            link(
                &artifact,
                &[],
                &link_line,
                request.target.as_deref(),
                request.opt_level != OptLevel::None,
            )?;
            // The key is written once the executable is standing, so a build
            // that died between the object and the link is not taken for one
            // that finished.
            key.store(&key_file);
            if let Some(path) = out_override {
                std::fs::copy(&artifact.executable, path).map_err(|e| io_failure(path, e))?;
            }
        }
        Emit::Ast => unreachable!("`--emit=ast` returns before code generation"),
    }
    Ok(artifact)
}

/// The `#[test]` functions a program declares, in the order they were
/// written. A test that takes parameters or answers something is not a test;
/// the program hears about it before anything runs.
fn test_functions(analyzed: &Analyzed) -> Result<Vec<(String, Span, bool)>, Failure> {
    let mut tests = Vec::new();
    let mut complaints = Vec::new();
    for function in analyzed.program.functions() {
        if !function
            .attributes
            .iter()
            .any(|attribute| attribute.name == "test")
        {
            continue;
        }
        let answers_with_a_verdict = matches!(
            &function.return_ty,
            Some(Type::Named { name, .. }) if name == "Result"
        );
        if function.params.is_empty() && (function.return_ty.is_none() || answers_with_a_verdict) {
            tests.push((
                function.name.name.clone(),
                function.span,
                answers_with_a_verdict,
            ));
            continue;
        }
        complaints.push(
            Diagnostic::error(
                code::BAD_MAIN_SIGNATURE,
                format!(
                    "`{}` is marked `#[test]`, which takes no parameters and returns nothing or a `Result`",
                    function.name.name
                ),
            )
            .with_span(function.span),
        );
    }
    if !complaints.is_empty() {
        return Err(Failure::bare(complaints));
    }
    Ok(tests)
}

/// The program that runs one test: the source's declarations without its
/// `main`, and a generated `main` whose whole body is calling the test. The
/// test runs exactly as `duxc run` would run it — same context, same debug
/// runtime, same exit through `atexit` — and the executable is alone, so
/// whatever it prints and leaks belongs to that one test.
fn build_verdict(name: &str, span: Span) -> Stmt {
    Stmt::Match {
        subject: Expr::Call {
            callee: Box::new(Expr::Ident {
                name: name.to_string(),
                span,
            }),
            args: Vec::new(),
            span,
        },
        arms: vec![
            MatchArm {
                pattern: Pattern::Tuple {
                    qualifier: None,
                    name: "Ok".to_string(),
                    elements: vec![Pattern::Wildcard { span }],
                    span,
                },
                guard: None,
                body: MatchBody::Block(Block {
                    stmts: Vec::new(),
                    span,
                }),
                span,
            },
            MatchArm {
                pattern: Pattern::Tuple {
                    qualifier: None,
                    name: "Err".to_string(),
                    elements: vec![Pattern::Wildcard { span }],
                    span,
                },
                guard: None,
                body: MatchBody::Block(Block {
                    stmts: vec![Stmt::Expr {
                        expr: Expr::Call {
                            callee: Box::new(Expr::Ident {
                                name: "assert_always".to_string(),
                                span,
                            }),
                            args: vec![Expr::Bool { value: false, span }],
                            span,
                        },
                        span,
                    }],
                    span,
                }),
                span,
            },
        ],
        span,
    }
}

/// The name the entry the build writes for one test carries.
fn harness_name(test: &str) -> String {
    format!("dux_test_{test}")
}

/// The entry the build writes for one test: its own name, and a body that is
/// the call, with the verdict arms when the test answers with a `Result`. It
/// is lowered the way `main` is, in the object that holds the program, and the
/// `main` the link calls is written in an object of its own (D57).
fn harness_entry(test: &str, name: &str, span: Span, verdict: bool) -> FnDecl {
    FnDecl {
        attributes: Vec::new(),
        private: false,
        name: Ident::new(name, span),
        type_params: Vec::new(),
        params: Vec::new(),
        return_ty: None,
        body: Block {
            stmts: if verdict {
                vec![build_verdict(test, span)]
            } else {
                vec![Stmt::Expr {
                    expr: Expr::Call {
                        callee: Box::new(Expr::Ident {
                            name: test.to_string(),
                            span,
                        }),
                        args: Vec::new(),
                        span,
                    },
                    span,
                }]
            },
            span,
        },
        has_body: true,
        span,
    }
}

/// The program one test run is built from: everything the source wrote, and
/// one entry per `#[test]` function. The entries belong to the build, so they
/// join the program after the source was checked.
fn harness_program(tests: &[(String, Span, bool)], program: &Program) -> Result<Program, Failure> {
    let mut program = program.clone();
    for (test, span, verdict) in tests {
        let name = harness_name(test);
        if program.function_named(&name).is_some() {
            return Err(Failure::bare(vec![Diagnostic::error(
                code::DUPLICATE_DEFINITION,
                format!("`{test}` cannot be a `#[test]` function: the harness needs `{name}`"),
            )
            .with_note("a test's entry is written beside it, and this program declares that name")
            .with_help(
                "rename the test, or the function that answers with `{name}`",
            )]));
        }
        program
            .decls
            .push(Decl::Fn(harness_entry(test, &name, *span, *verdict)));
    }
    Ok(program)
}

/// Compile one executable per `#[test]` function and run each alone. The
/// program is built once, into one object every test links against; each test
/// adds an object of its own, which holds nothing but the entry, and runs in a
/// process of its own. A test that stops by signal still reports itself; the
/// tests after it run. The answer is (passed, failed).
pub fn run_tests(
    source: &Path,
    out_dir: &Path,
    verbose: bool,
    deps: &[PathBuf],
    stdout: &mut impl std::io::Write,
) -> Result<(usize, usize), Failure> {
    let mut analyzed = analyze_with(source, deps)?;
    // A test file is entered through its tests, not through a `main` it is
    // not expected to have; the harness supplies the entry either way.
    analyzed
        .diagnostics
        .retain(|diagnostic| diagnostic.code != code::NO_MAIN);
    if analyzed.has_errors() {
        return Err(Failure {
            sources: analyzed.sources,
            diagnostics: analyzed.diagnostics,
        });
    }
    let tests = test_functions(&analyzed)?;
    if tests.is_empty() {
        return Err(Failure::bare(vec![Diagnostic::error(
            code::NO_MAIN,
            format!("{} writes no `#[test]` function", source.display()),
        )
        .with_note("a test is `#[test] fn name()`, and the harness calls each one alone")
        .with_help("write `#[test] fn it_works() { .. }`")]));
    }
    let request = BuildRequest {
        source,
        deps: deps.to_vec(),
        out_dir: out_dir.to_path_buf(),
        emit: Emit::Execute,
        opt_level: OptLevel::None,
        bounds_check: BoundsCheck::Auto,
        target: None,
    };
    let stem = output_stem(source);
    let names: Vec<String> = tests.iter().map(|(test, ..)| harness_name(test)).collect();
    let mut program = harness_program(&tests, &analyzed.program)?;
    let libraries = libraries(&program, source);
    let mut options = match promises(&analyzed, &request) {
        Ok(options) => options,
        Err(diagnostics) => {
            return Err(Failure {
                sources: analyzed.sources,
                diagnostics,
            })
        }
    };
    options.harness = names.clone();
    // One object holds the program and every test in it, and every test links an
    // entry of its own beside it. The object is the expensive part, and it is
    // the answer to a question the run can measure: the same text and the same
    // promises mean the same object, whatever the tests then say.
    let harness_stem = format!("{stem}-harness");
    let shared_object = out_dir.join(format!("{harness_stem}.o"));
    let key = BuildKey::of(
        &analyzed.sources,
        source,
        out_dir,
        &options,
        &linker_command(),
        &libraries,
    );
    let key_file = key.file_in(&harness_stem);
    if !(key.is_the_answer_already(&key_file) && shared_object.is_file()) {
        let shared =
            match CompiledModule::build_without_entry(&mut program, options, &analyzed.sources) {
                Ok(module) => module,
                Err(diagnostics) => {
                    return Err(Failure {
                        sources: analyzed.sources,
                        diagnostics,
                    })
                }
            };
        package(&shared, &request, &harness_stem)?;
        // The object is on disk and whole, which is all the key promises.
        key.store(&key_file);
    }
    let mut passed = 0;
    let mut failed = 0;
    for (name, ..) in &tests {
        let test_stem = format!("{stem}-{name}");
        let executable = out_dir.join(&test_stem);
        let test_key = key.file_in(&test_stem);
        // A test's own object holds the one call into the program object, so
        // when the program object was kept and this test's key says the call is
        // the one written before, the run spends its time on the running, which
        // is the part that cannot be skipped.
        if !(key.is_the_answer_already(&test_key) && executable.is_file()) {
            let entry =
                CompiledModule::build_entry_to(&harness_name(name), entry_options(&request))
                    .map_err(Failure::bare)?;
            let artifact = package(&entry, &request, &test_stem)?;
            link(&artifact, &[shared_object.clone()], &libraries, None, false)?;
            key.store(&test_key);
        }
        let output = std::process::Command::new(&executable)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .output()
            .map_err(|e| {
                Failure::bare(vec![Diagnostic::error(
                    code::LINK_FAILED,
                    format!("cannot execute {}: {e}", executable.display()),
                )])
            })?;
        let status = exit_code(&output.status);
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        let complained = String::from_utf8_lossy(&output.stderr).into_owned();
        // The debug runtime speaks its leak report at the exit of every test
        // process, and a test that finishes with memory still held has
        // answered wrongly even though its exit code says otherwise.
        let leaked = complained.contains("dux: leaked");
        if status == 0 && !leaked {
            passed += 1;
            writeln!(stdout, "test {name} ... ok").map_err(|e| io_failure(source, e))?;
        } else {
            failed += 1;
            if status == 0 {
                writeln!(stdout, "test {name} ... FAILED (leaked memory)")
                    .map_err(|e| io_failure(source, e))?;
            } else {
                writeln!(stdout, "test {name} ... FAILED (exit {status})")
                    .map_err(|e| io_failure(source, e))?;
            }
        }
        if status != 0 || leaked || verbose {
            for line in said.lines().chain(complained.lines()) {
                writeln!(stdout, "  | {line}").map_err(|e| io_failure(source, e))?;
            }
        }
    }
    Ok((passed, failed))
}

fn emit_ast(
    request: &BuildRequest,
    out_override: Option<&std::path::Path>,
) -> Result<BuiltArtifact, Failure> {
    let analyzed = analyze(request.source)?;
    let blocking: Vec<Diagnostic> = analyzed
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error && d.code != code::UNSUPPORTED_IN_BUILD)
        .cloned()
        .collect();
    if !blocking.is_empty() {
        return Err(Failure {
            sources: analyzed.sources,
            diagnostics: blocking,
        });
    }
    std::fs::create_dir_all(&request.out_dir).map_err(|e| {
        Failure::bare(vec![Diagnostic::error(
            code::SOURCE_IO,
            format!("cannot create {}: {e}", request.out_dir.display()),
        )])
    })?;
    let path = out_override.map(|p| p.to_path_buf()).unwrap_or_else(|| {
        request
            .out_dir
            .join(format!("{}.ast", output_stem(request.source)))
    });
    write_file(&path, dux_ast::dump::dump(&analyzed.program).as_bytes())?;
    Ok(BuiltArtifact {
        object: path.clone(),
        executable: path,
        reused: false,
        ir: String::new(),
        data_layout: String::new(),
    })
}

pub fn run(
    request: &BuildRequest,
    args: &[String],
    stdout: &mut impl std::io::Write,
) -> Result<i32, Failure> {
    let artifact = build(request, None)?;
    let output = std::process::Command::new(&artifact.executable)
        .args(args)
        // The program's input is the caller's to give: `duxc run day.dux < input.txt`
        // reaches the program, which is how a program that reads its own text runs.
        .stdin(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| {
            Failure::bare(vec![Diagnostic::error(
                code::LINK_FAILED,
                format!("cannot execute {}: {e}", artifact.executable.display()),
            )])
        })?;
    stdout
        .write_all(&output.stdout)
        .map_err(|e| Failure::bare(vec![io_diagnostic(e)]))?;
    let _ = stdout.flush();
    // A program killed by a signal reports itself the way a shell would:
    // 128 plus the signal, so `duxc run` on a segfault says 139.
    Ok(exit_code(&output.status))
}

fn exit_code(status: &std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    match status.code() {
        Some(code) => code,
        None => 128 + status.signal().unwrap_or(0),
    }
}

/// Compile every C translation unit to bitcode, or point at the cached
/// one. The cache key is the content of everything that feeds clang —
/// the generated source, the flags, the include paths, the header file
/// itself and the compiler's version line — so an edit to a header, a new
/// `-D` or a toolchain upgrade each miss the cache exactly once.
fn build_c_bitcode(
    units: &[CUnit],
    out_dir: &Path,
    target: Option<&str>,
) -> Result<Vec<PathBuf>, Failure> {
    if units.is_empty() {
        return Ok(Vec::new());
    }
    let compiler = std::env::var("DUX_CC").unwrap_or_else(|_| "clang".to_string());
    let version = cc_version(&compiler)?;
    let cache = out_dir.join("cimport");
    std::fs::create_dir_all(&cache).map_err(|e| {
        Failure::bare(vec![Diagnostic::error(
            code::SOURCE_IO,
            format!("cannot create {}: {e}", cache.display()),
        )])
    })?;
    let mut paths = Vec::new();
    for unit in units {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= *byte as u64;
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
        };
        mix(unit.source.as_bytes());
        for header in &unit.headers {
            mix(header.as_bytes());
        }
        mix(version.as_bytes());
        if let Some(triple) = target {
            mix(triple.as_bytes());
        }
        for part in unit.flags.iter().chain(unit.include_paths.iter()) {
            mix(part.as_bytes());
        }
        // Every header the source names, if it is a file on disk: an edit
        // to a project header misses the cache; a system header is the
        // toolchain's own business (and its version is in the hash).
        for dir in &unit.include_paths {
            for header in &unit.headers {
                let file = PathBuf::from(dir).join(header);
                if let Ok(text) = std::fs::read(&file) {
                    mix(&text);
                }
            }
        }
        let bitcode = cache.join(format!("{hash:016x}.bc"));
        if bitcode.is_file() {
            if !paths.contains(&bitcode) {
                paths.push(bitcode);
            }
            continue;
        }
        let source_path = cache.join(format!("{hash:016x}.c"));
        std::fs::write(&source_path, &unit.source).map_err(|e| io_failure(&source_path, e))?;
        let output = std::process::Command::new(&compiler)
            .arg("-c")
            .arg("-emit-llvm")
            .arg("-w")
            .args(target.map(|triple| format!("--target={triple}")))
            .args(&unit.flags)
            .args(unit.include_paths.iter().map(|dir| format!("-I{dir}")))
            .arg("-o")
            .arg(&bitcode)
            .arg(&source_path)
            .stderr(std::process::Stdio::piped())
            .output()
            .map_err(|e| {
                Failure::bare(vec![Diagnostic::error(
                    code::LINK_FAILED,
                    format!(
                        "cannot run `{compiler}` for `{}`: {e}",
                        unit.headers.join(", ")
                    ),
                )])
            })?;
        if !output.status.success() {
            return Err(Failure::bare(vec![Diagnostic::error(
                code::LINK_FAILED,
                format!(
                    "`{compiler}` could not compile `{}`: {}",
                    unit.headers.join(", "),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            )]));
        }
        paths.push(bitcode);
    }
    Ok(paths)
}

fn cc_version(compiler: &str) -> Result<String, Failure> {
    let output = std::process::Command::new(compiler)
        .arg("--version")
        .output()
        .map_err(|e| {
            Failure::bare(vec![Diagnostic::error(
                code::LINK_FAILED,
                format!("cannot run `{compiler}`: {e}"),
            )])
        })?;
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .to_string())
}

fn write_file(path: &std::path::Path, bytes: &[u8]) -> Result<(), Failure> {
    std::fs::write(path, bytes).map_err(|e| io_failure(path, e))
}

fn io_failure(path: &std::path::Path, error: std::io::Error) -> Failure {
    Failure::bare(vec![Diagnostic::error(
        code::SOURCE_IO,
        format!("cannot write {}: {error}", path.display()),
    )])
}

fn io_diagnostic(error: std::io::Error) -> Diagnostic {
    Diagnostic::error(code::SOURCE_IO, format!("cannot write output: {error}"))
}

fn link(
    artifact: &BuiltArtifact,
    beside: &[std::path::PathBuf],
    libraries: &[String],
    target: Option<&str>,
    gc_sections: bool,
) -> Result<(), Failure> {
    let linker = linker_command();
    let mut command = std::process::Command::new(&linker);
    let elf = target
        .map(|triple| triple.contains("linux") || triple.contains("gnu"))
        .unwrap_or(cfg!(target_os = "linux"));
    command
        .args(target.map(|triple| format!("--target={triple}")))
        .arg(&artifact.object)
        .args(beside)
        .args(if gc_sections && elf {
            Some("-Wl,--gc-sections")
        } else {
            None
        })
        .arg("-o")
        .arg(&artifact.executable)
        .stderr(std::process::Stdio::inherit());
    // A library is named by the declaration that needs it, never by a link
    // line the user writes: `#[link(name = "m")]` says where a symbol lives,
    // and a `pkg_config` entry answers with the linker's own tokens —
    // `-lz`, `-L/usr/local/lib`, all of it — which pass through as said.
    for argument in libraries {
        command.arg(argument);
    }
    let status = command.status().map_err(|e| {
        Failure::bare(vec![Diagnostic::error(
            code::LINK_FAILED,
            format!("cannot run the linker `{linker}`: {e}"),
        )
        .with_note(
            "set DUX_LINKER to pick another linker. clang is the one this compiler asks for",
        )])
    })?;
    if !status.success() {
        return Err(Failure::bare(vec![Diagnostic::error(
            code::LINK_FAILED,
            format!("`{linker}` exited with a failure status"),
        )]));
    }
    // A linker writing for Windows answers an `-o name` request with
    // `name.exe`, whether it was asked to or not. The artifact names its
    // executable, so a stray extension gets renamed back into place.
    if !artifact.executable.exists() {
        let suffixed = artifact.executable.with_extension("exe");
        if suffixed.is_file() {
            std::fs::rename(&suffixed, &artifact.executable)
                .map_err(|e| io_failure(&artifact.executable, e))?;
        }
    }
    Ok(())
}

/// The libraries a `pkg_config: "name"` entry asks pkg-config for. The flags
/// are the tool's answer, not ours to invent; a missing pkg-config or a
/// missing package is the diagnostic, not a silent shrug.
fn pkg_config(package: &str, mode: &str) -> Result<Vec<String>, Diagnostic> {
    let tool = std::env::var("DUX_PKG_CONFIG").unwrap_or_else(|_| "pkg-config".to_string());
    let output = std::process::Command::new(&tool)
        .arg(format!("--{mode}"))
        .arg(package)
        .output()
        .map_err(|e| {
            Diagnostic::error(
                code::LINK_FAILED,
                format!("cannot run `{tool}` for `{package}`: {e}"),
            )
        })?;
    if !output.status.success() {
        return Err(Diagnostic::error(
            code::LINK_FAILED,
            format!(
                "`{tool} --{mode} {package}` failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .map(|token| token.to_string())
        .collect())
}

/// Every `c_import` namespace in the program, filled with the Dux the
/// C mapping table writes for its header.
#[allow(clippy::too_many_arguments)]
fn fill_c_modules(
    entry: &Path,
    sources: &mut SourceMap,
    program: &mut Program,
    diagnostics: &mut Vec<Diagnostic>,
    namespaces: &mut Vec<CNamespace>,
) -> Vec<CUnit> {
    let home = entry
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let mut units: Vec<CUnit> = Vec::new();
    let mut doors: Vec<(Vec<String>, Vec<String>, dux_source::Span, String)> = Vec::new();
    for decl in &mut program.decls {
        if let Decl::Namespace(module) = decl {
            fill_module(
                module,
                entry,
                &home,
                "",
                sources,
                diagnostics,
                namespaces,
                &mut units,
                &mut doors,
            );
        }
    }
    units
}

/// One module and, unless it is a header waiting to be filled, everything
/// nested inside it. A header namespace a library file declares is as real
/// as one the entry file declares: whoever imports the library inherits
/// the whole view of the C the library was written against.
#[allow(clippy::too_many_arguments)]
fn fill_module(
    module: &mut NamespaceDecl,
    entry: &Path,
    home: &Path,
    spelled: &str,
    sources: &mut SourceMap,
    diagnostics: &mut Vec<Diagnostic>,
    namespaces: &mut Vec<CNamespace>,
    units: &mut Vec<CUnit>,
    doors: &mut Vec<(Vec<String>, Vec<String>, dux_source::Span, String)>,
) {
    let mut headers: Vec<String> = Vec::new();
    let mut flags: Vec<String> = Vec::new();
    let mut packages: Vec<String> = Vec::new();
    let mut defines: Vec<(String, String)> = Vec::new();
    for entry in &module.setup {
        match entry {
            CSetup::Include { header, .. } => headers.push(header.clone()),
            CSetup::Flag { flag, .. } => flags.push(flag.clone()),
            CSetup::PkgConfig { package, .. } => packages.push(package.clone()),
            CSetup::Define { name, value, .. } => defines.push((name.clone(), value.clone())),
            CSetup::Link { .. } => {}
        }
    }
    if headers.is_empty() {
        for decl in &mut module.decls {
            if let Decl::Namespace(inner) = decl {
                let nested = format!("{spelled}{}.", module.name.name);
                fill_module(
                    inner,
                    entry,
                    home,
                    &nested,
                    sources,
                    diagnostics,
                    namespaces,
                    units,
                    doors,
                );
            }
        }
        return;
    }
    let mut include_paths = vec![home.to_string_lossy().into_owned()];
    // A `[cdeps]` in the manifest is the program saying what it assumes
    // about C once, for every header the program imports.
    if let Some((_, manifest)) = find_manifest(entry) {
        for package in manifest.cdep_packages() {
            if !packages.contains(&package.to_string()) {
                packages.push(package.to_string());
            }
        }
    }
    for package in packages {
        match pkg_config(&package, "cflags") {
            Ok(tokens) => {
                for token in tokens {
                    if let Some(dir) = token.strip_prefix("-I") {
                        include_paths.push(dir.to_string());
                    } else if token.starts_with("-D") {
                        flags.push(token);
                    }
                }
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    for (name, value) in &defines {
        let flag = format!("-D{name}={value}");
        if !flags.contains(&flag) {
            flags.push(flag);
        }
    }
    // Two `c_import`s that read the same headers spell two
    // distinct vocabularies — the same `Vector3` twice, and no conversion
    // between them. The workable convention is one module holding the door
    // and every other module walking through it; say so where the second
    // door is written, because the type error it causes names neither.
    let mut door = headers.clone();
    door.extend(flags.clone());
    door.sort();
    let spelled_door = format!("{spelled}{}", module.name.name);
    if let Some((_, _, first_span, first_door)) =
        doors.iter().find(|(other, _, _, _)| *other == door)
    {
        diagnostics.push(
            Diagnostic::warning(
                code::DUPLICATE_C_IMPORT,
                format!("`{spelled_door}` imports the same C headers as `{first_door}`"),
            )
            .with_span(module.name.span)
            .with_related(*first_span, "the first import of these headers is here")
            .with_help(
                "two namespaces of one header spell two distinct types, so let one package \
                 hold the `c_import` and the other `import` that module",
            ),
        );
    } else {
        doors.push((door, flags.clone(), module.name.span, spelled_door.clone()));
    }
    // Each header is read on its own, but the namespace speaks with
    // one voice: declarations that two headers both declare are kept
    // once, the whole namespace is spelled once, and the translation
    // unit that carries the definitions includes all of them.
    let mut declarations: Vec<dux_cinterop::CDecl> = Vec::new();
    let mut missed: Vec<dux_cinterop::Skipped> = Vec::new();
    for header in &headers {
        let request = dux_cinterop::Import {
            header: header.clone(),
            flags: flags.clone(),
            include_paths: include_paths.clone(),
        };
        match dux_cinterop::import(&request) {
            Ok(seen) => {
                for declaration in seen.decls {
                    let clash = declarations.iter().any(|other| {
                        std::mem::discriminant(other) == std::mem::discriminant(&declaration)
                            && other.name() == declaration.name()
                    });
                    if !clash {
                        declarations.push(declaration);
                    }
                }
                missed.extend(seen.skipped);
            }
            Err(failure) => diagnostics.extend(failure),
        }
    }
    // The doorway's prefix is built from the whole spelled path, not the
    // block's one word: two packages may name their namespaces the same
    // word, and a wrapper two translation units both define is one symbol
    // twice at link time.
    let mangle = format!("{spelled}{}", module.name.name).replace('.', "_");
    let (text, unspellable, mut crossed) = dux_cinterop::spell_report(&mangle, &declarations);
    missed.extend(unspellable);
    missed.sort_by(|one, other| one.name.cmp(&other.name));
    missed.dedup();
    crossed.sort();
    namespaces.push(CNamespace {
        namespace: module.name.name.clone(),
        header: headers.join(", "),
        crossed,
        skipped: missed,
    });
    let id = sources.add(format!("<c_import {}>", headers.join(", ")), text);
    let lexed = dux_lexer::lex(sources, id);
    diagnostics.extend(lexed.diagnostics);
    let parsed = parse(sources, &lexed.tokens);
    diagnostics.extend(parsed.diagnostics);
    module.decls = parsed.program.decls;
    units.push(CUnit {
        source: dux_cinterop::c_source(&mangle, &headers, &defines, &declarations),
        headers,
        flags,
        include_paths,
    });
}

/// The libraries the program's `extern` blocks asked for, in the order they
/// were declared and named once each.
fn libraries(program: &Program, entry: &Path) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    for entry in program.scoped() {
        let Decl::Extern(block) = entry.decl else {
            continue;
        };
        for attribute in &block.attributes {
            if attribute.name != "link" {
                continue;
            }
            for argument in &attribute.arguments {
                let AttributeArgument::Named(key, value) = argument else {
                    continue;
                };
                if key == "name" {
                    let flag = format!("-l{value}");
                    if !named.contains(&flag) {
                        named.push(flag);
                    }
                }
            }
        }
    }
    for entry in program.scoped() {
        let Decl::Namespace(module) = entry.decl else {
            continue;
        };
        for entry in &module.setup {
            if let CSetup::Link { library, .. } = entry {
                let flag = format!("-l{library}");
                if !named.contains(&flag) {
                    named.push(flag);
                }
            }
            if let CSetup::PkgConfig { package, .. } = entry {
                if let Ok(tokens) = pkg_config(package, "libs") {
                    for token in tokens {
                        if !named.contains(&token) {
                            named.push(token);
                        }
                    }
                }
            }
        }
    }
    if let Some((_, manifest)) = find_manifest(entry) {
        for package in manifest.cdep_packages() {
            if let Ok(tokens) = pkg_config(package, "libs") {
                for token in tokens {
                    if !named.contains(&token) {
                        named.push(token);
                    }
                }
            }
        }
    }
    named
}

fn linker_command() -> String {
    std::env::var("DUX_LINKER").unwrap_or_else(|_| "clang".to_string())
}

fn output_stem(source: &std::path::Path) -> String {
    entry_file(source)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "dux_program".to_string())
}

pub fn warning_count(diagnostics: &[Diagnostic]) -> usize {
    diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_stem_drops_the_extension() {
        assert_eq!(output_stem(std::path::Path::new("a/b/hello.dux")), "hello");
        assert_eq!(output_stem(std::path::Path::new("weird")), "weird");
    }

    #[test]
    fn missing_source_is_a_diagnostic_not_a_panic() {
        let failure = analyze(std::path::Path::new("/nonexistent/nope.dux")).unwrap_err();
        assert_eq!(failure.diagnostics[0].code, code::SOURCE_IO);
        assert!(failure.has_errors());
    }

    #[test]
    fn warnings_are_counted_separately_from_errors() {
        let diagnostics = vec![
            Diagnostic::warning("W0001", "unused"),
            Diagnostic::error(code::NO_MAIN, "nope"),
        ];
        assert_eq!(warning_count(&diagnostics), 1);
        assert!(dux_diag::has_errors(&diagnostics));
    }
}
