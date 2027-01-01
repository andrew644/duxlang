use dux_ast::{FnDecl, Program};
use dux_diag::{code, Diagnostic};
use inkwell::context::Context;
use inkwell::module::Module;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine,
};
use inkwell::OptimizationLevel;
use std::path::Path;

mod lower;
mod runtime;
mod strip;

use lower::Emitter;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OptLevel {
    None,
    Balanced,
    Aggressive,
}

impl OptLevel {
    pub fn pipeline(self) -> &'static str {
        match self {
            OptLevel::None => "default<O0>",
            OptLevel::Balanced => "default<O2>",
            OptLevel::Aggressive => "default<O3>",
        }
    }

    fn inkwell(self) -> OptimizationLevel {
        match self {
            OptLevel::None => OptimizationLevel::None,
            OptLevel::Balanced => OptimizationLevel::Default,
            OptLevel::Aggressive => OptimizationLevel::Aggressive,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundsCheck {
    /// Check in a debug build and stand aside in a release one.
    Auto,
    On,
    Off,
}

impl BoundsCheck {
    pub fn parse(word: &str) -> Option<BoundsCheck> {
        match word {
            "auto" => Some(BoundsCheck::Auto),
            "on" => Some(BoundsCheck::On),
            "off" => Some(BoundsCheck::Off),
            _ => None,
        }
    }

    /// Whether the running program stops at an index that lands outside its
    /// view. `Auto` follows the build: a debug build checks, a release one
    /// trusts the index the compiler cannot see.
    pub fn enabled(self, debug: bool) -> bool {
        match self {
            BoundsCheck::Auto => debug,
            BoundsCheck::On => true,
            BoundsCheck::Off => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub opt_level: OptLevel,
    /// Head every allocation with bookkeeping so a double free is trapped and
    /// unreleased memory is reported at exit. Off in a release build.
    pub debug_allocator: bool,
    /// Stop the program where an index lands outside its array, slice, or
    /// string, naming the source line the index was written on.
    pub bounds_checks: bool,
    /// Compiled C translation units, as LLVM bitcode, linked into the module
    /// before lowering begins. The `c_import` road delivers definitions
    /// this way: what clang compiled is part of the program, not something
    /// the linker has to go find.
    pub bitcode: Vec<std::path::PathBuf>,
    /// The triple to build for, when the program is not built for this
    /// machine: `x86_64-pc-windows-gnu` and the like. Absent means the
    /// host, which is what every build was before crossing existed.
    pub target: Option<String>,
    /// Names the build asks to keep. A name here is a name this module holds
    /// for someone outside it, so its function is written even when no call in
    /// the program reaches it: a test harness writes its entry after the object
    /// it calls into is already built.
    pub keep: Vec<String>,
    /// Names the build wrote entries for. Each is lowered the way `main` is
    /// lowered: it binds the root context, arms the leak report and answers
    /// with 0, it keeps what it calls, and it takes no hidden allocator, so
    /// the object that calls it needs nothing but its name (D57).
    pub harness: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            opt_level: OptLevel::None,
            debug_allocator: true,
            bounds_checks: true,
            bitcode: Vec::new(),
            target: None,
            keep: Vec::new(),
            harness: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub enum CodegenError {
    Llvm(String),
    Io(String),
}

impl CodegenError {
    pub fn to_diagnostic(&self) -> Diagnostic {
        match self {
            CodegenError::Llvm(message) => {
                Diagnostic::error(code::CODEGEN_FAILED, format!("llvm: {message}"))
            }
            CodegenError::Io(message) => {
                Diagnostic::error(code::CODEGEN_FAILED, format!("io: {message}"))
            }
        }
    }
}

#[derive(Debug)]
pub struct CompiledModule {
    module: Module<'static>,
    machine: TargetMachine,
}

fn process_context() -> &'static Context {
    thread_local! {
        static CONTEXT: &'static Context = Box::leak(Box::new(Context::create()));
    }
    CONTEXT.with(|context| *context)
}

impl CompiledModule {
    pub fn build(
        program: &mut Program,
        options: Options,
    ) -> Result<CompiledModule, Vec<Diagnostic>> {
        Self::build_with_line_tables(program, options, &dux_source::SourceMap::new())
    }

    /// Build with a line table: when the `SourceMap` is non-empty the module
    /// carries `!llvm.dbg.cu` metadata and every statement its line and
    /// column, so generated programs are steppable and backtrace-able.
    pub fn build_with_line_tables(
        program: &mut Program,
        options: Options,
        sources: &dux_source::SourceMap,
    ) -> Result<CompiledModule, Vec<Diagnostic>> {
        Self::build_one(program, options, sources, true)
    }

    /// Build a module the program is not entered from. Its `fn main()` is
    /// lowered as an ordinary function, named as every other function is, so
    /// another object can carry the `main` the link calls without two of them
    /// meeting. `Options::keep` is how such a module says what it must hold
    /// for that other object to find.
    pub fn build_without_entry(
        program: &mut Program,
        options: Options,
        sources: &dux_source::SourceMap,
    ) -> Result<CompiledModule, Vec<Diagnostic>> {
        Self::build_one(program, options, sources, false)
    }

    /// The object a test's process starts from: `main`, one call, and the
    /// answer. The name is the harness function the build wrote into the other
    /// object, and that is where the root context is bound and the leak report
    /// armed, so this module carries no runtime of its own and nothing crosses
    /// the boundary but a call that takes nothing (D57).
    pub fn build_entry_to(
        named: &str,
        options: Options,
    ) -> Result<CompiledModule, Vec<Diagnostic>> {
        let context = process_context();
        let module = context.create_module("dux_test_entry");
        let machine = target_machine(options.opt_level, options.target.as_deref())?;
        module.set_triple(&machine.get_triple());
        module.set_data_layout(&machine.get_target_data().get_data_layout());
        let runner = module.add_function(named, context.i32_type().fn_type(&[], false), None);
        let main = module.add_function("main", context.i32_type().fn_type(&[], false), None);
        let block = context.append_basic_block(main, "entry");
        let builder = context.create_builder();
        builder.position_at_end(block);
        let answered = builder
            .build_call(runner, &[], "answered")
            .map_err(unwritable)?
            .try_as_basic_value()
            .basic()
            .ok_or_else(|| {
                vec![Diagnostic::error(
                    code::CODEGEN_FAILED,
                    format!("`{named}` answers with nothing"),
                )]
            })?;
        let _ = builder.build_return(Some(&answered));
        module.verify().map_err(unwritable)?;
        if options.opt_level != OptLevel::None {
            Self::spread_into_sections(&module);
        }
        Ok(CompiledModule { module, machine })
    }

    fn build_one(
        program: &mut Program,
        options: Options,
        sources: &dux_source::SourceMap,
        entry: bool,
    ) -> Result<CompiledModule, Vec<Diagnostic>> {
        let context = process_context();
        let module = context.create_module(module_name(program));
        let machine = target_machine(options.opt_level, options.target.as_deref())?;
        let triple = options
            .target
            .clone()
            .unwrap_or_else(|| machine.get_triple().as_str().to_string_lossy().into_owned());
        let windows = triple.contains("windows");
        module.set_triple(&machine.get_triple());
        module.set_data_layout(&machine.get_target_data().get_data_layout());

        // C's definitions arrive before Dux's: a header-only library lives
        // in the module itself, and the extern declarations the lowering
        // writes find the definitions already waiting for them.
        for path in &options.bitcode {
            let bitcode = Module::parse_bitcode_from_path(path, context).map_err(|e| {
                vec![Diagnostic::error(
                    code::CODEGEN_FAILED,
                    format!("`{}` is not readable bitcode: {e}", path.display()),
                )]
            })?;
            module.link_in_module(bitcode).map_err(|e| {
                vec![Diagnostic::error(
                    code::CODEGEN_FAILED,
                    format!("cannot link `{}`: {e}", path.display()),
                )]
            })?;
        }

        if entry {
            select_main(program)?;
        }
        let mut emitter = Emitter::new(context, sources.clone(), windows);
        emitter.entry = entry;
        emitter.harness.extend(options.harness.iter().cloned());
        let mut roots = if entry {
            vec!["main".to_string()]
        } else {
            Vec::new()
        };
        roots.extend(options.keep.iter().cloned());
        roots.extend(options.harness.iter().cloned());
        emitter.roots = roots.clone();
        emitter.debug_allocator = options.debug_allocator;
        emitter.bounds_checks = options.bounds_checks;
        let diagnostics = emitter.lower(&module, program);
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        module.verify().map_err(|e| {
            vec![Diagnostic::error(
                code::CODEGEN_FAILED,
                format!("generated module is invalid: {e}"),
            )]
        })?;
        strip::drop_what_nothing_reaches(&module, &roots);
        run_passes(&module, &machine, options.opt_level)?;
        if options.opt_level != OptLevel::None {
            Self::spread_into_sections(&module);
        }
        Ok(CompiledModule { module, machine })
    }

    /// Release objects park every function in a section of its own, so the
    /// linker's `--gc-sections` can drop the ones nothing reaches.
    fn spread_into_sections(module: &Module) {
        for function in module.get_functions() {
            let name = function.get_name().to_string_lossy().into_owned();
            if name.is_empty() || function.get_first_basic_block().is_none() {
                continue;
            }
            let mut section = String::from(".text.");
            for letter in name.chars() {
                if letter.is_ascii_alphanumeric() || letter == '_' || letter == '.' {
                    section.push(letter);
                } else {
                    section.push('_');
                }
            }
            function.set_section(Some(&section));
        }
    }

    pub fn write_object(&self, path: &Path) -> Result<(), CodegenError> {
        self.machine
            .write_to_file(&self.module, FileType::Object, path)
            .map_err(|e| CodegenError::Io(e.to_string()))
    }

    pub fn ir_text(&self) -> String {
        self.module.print_to_string().to_string()
    }

    pub fn data_layout(&self) -> String {
        self.machine
            .get_target_data()
            .get_data_layout()
            .as_str()
            .to_string_lossy()
            .into_owned()
    }
}

/// The triple this machine would build for when asked nothing else.
pub fn host_triple() -> String {
    TargetMachine::get_default_triple()
        .as_str()
        .to_string_lossy()
        .into_owned()
}

fn unwritable<Problem: std::fmt::Debug>(problem: Problem) -> Vec<Diagnostic> {
    vec![Diagnostic::error(
        code::CODEGEN_FAILED,
        format!("cannot write the test entry: {problem:?}"),
    )]
}

fn target_machine(
    opt_level: OptLevel,
    target: Option<&str>,
) -> Result<TargetMachine, Vec<Diagnostic>> {
    Target::initialize_all(&InitializationConfig::default());
    let written = target.map(inkwell::targets::TargetTriple::create);
    let host = TargetMachine::get_default_triple();
    let triple = written.as_ref().unwrap_or(&host);
    let target = Target::from_triple(triple).map_err(|e| {
        vec![Diagnostic::error(
            code::CODEGEN_FAILED,
            format!(
                "no backend for `{}`: {e}",
                triple.as_str().to_string_lossy()
            ),
        )]
    })?;
    target
        .create_target_machine(
            triple,
            "",
            "",
            opt_level.inkwell(),
            RelocMode::PIC,
            CodeModel::Default,
        )
        .ok_or_else(|| {
            vec![Diagnostic::error(
                code::CODEGEN_FAILED,
                format!(
                    "could not create a target machine for `{}`",
                    triple.as_str().to_string_lossy()
                ),
            )]
        })
}

fn run_passes(
    module: &Module,
    machine: &TargetMachine,
    opt_level: OptLevel,
) -> Result<(), Vec<Diagnostic>> {
    if opt_level == OptLevel::None {
        return Ok(());
    }
    module
        .run_passes(
            opt_level.pipeline(),
            machine,
            inkwell::passes::PassBuilderOptions::create(),
        )
        .map_err(|e| {
            vec![Diagnostic::error(
                code::CODEGEN_FAILED,
                format!("pass pipeline `{}` failed: {}", opt_level.pipeline(), e),
            )]
        })
}

fn module_name(program: &Program) -> &str {
    program
        .package
        .as_ref()
        .map(|p| p.name.as_str())
        .unwrap_or("dux_module")
}

fn select_main(program: &Program) -> Result<&FnDecl, Vec<Diagnostic>> {
    let Some(main) = program.find_function("main") else {
        return Err(vec![Diagnostic::error(
            code::NO_MAIN,
            "no `fn main()` in this program",
        )
        .with_note(
            "the entry point is `fn main()` in the package named `main`",
        )]);
    };
    if !main.params.is_empty() {
        return Err(vec![Diagnostic::error(
            code::BAD_MAIN_SIGNATURE,
            "`fn main()` takes no parameters",
        )
        .with_span(main.name.span)]);
    }
    if let Some(return_ty) = &main.return_ty {
        let ok = match return_ty {
            dux_ast::Type::Named { name, .. } => name == "i32" || name == "i64",
            _ => false,
        };
        if !ok {
            return Err(vec![Diagnostic::error(
                code::BAD_MAIN_SIGNATURE,
                "`fn main()` returns nothing or `i32`",
            )
            .with_span(return_ty.span())]);
        }
    }
    Ok(main)
}
