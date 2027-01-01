//! The canonical formatter: an AST printer whose output re-parses to the same
//! program. Layout is normalised (one statement per line, no semicolons, four
//! space indentation, one blank line between top level declarations) and the
//! parenthesisation is derived from the tree, never from the original text.
//! A blank line a program left between two of the lines it wrote — statements
//! of a block, fields of a struct, variants of an enum, arms of a `match` — is
//! written back, so the groups the program divided stay divided; a run of
//! blank lines becomes one, and a block says goodbye to the blank lines it
//! kept at either end.
//!
//! Comments are not part of the AST, so the printer cannot see them. It does
//! know where every declaration, statement, field, variant and arm came from,
//! so each line it lays down carries the source span it stands for; a placing
//! pass walks those spans beside the comments the lexer kept and sets each one
//! down where it was written — beside the code it trailed, or on its own line
//! above the code it introduced. A comment sitting inside something the printer
//! flattened onto its own line has no line to live on: the pass says so, and
//! the file is left exactly as it was found rather than rewritten around a
//! comment nobody would recognise.

use crate::*;
use dux_lexer::{hash_marks, Comment};
use dux_source::Span;

const MARK: char = '\u{1}';

#[derive(Debug)]
pub struct Formatted {
    pub text: String,
    pub lost: Vec<Span>,
}

struct Mark {
    start: u32,
    end: u32,
    flush: usize,
    kind: char,
}

fn line_mark(start: u32, end: u32, flush: usize, kind: char) -> String {
    format!("{MARK}{start}:{end}:{flush}:{kind}{MARK}")
}

fn opener(span: Span, flush: usize) -> String {
    line_mark(span.start, span.end(), flush, 'o')
}

fn leaf(span: Span, flush: usize) -> String {
    line_mark(span.start, span.end(), flush, 'l')
}

fn closing(end: u32, flush: usize) -> String {
    format!("{MARK}{end}:{end}:{flush}:o{MARK}\n")
}

/// The blank line a program left between two of the lines the printer is
/// about to write, marked with where it sits so a comment written above it
/// stays above it and one written below stays below.
fn blank_mark(at: u32, flush: usize) -> String {
    format!("{MARK}{at}:{at}:{flush}:b{MARK}\n")
}

fn take_mark(line: &str) -> (Option<Mark>, &str) {
    let Some(rest) = line.strip_prefix(MARK) else {
        return (None, line);
    };
    let Some(close) = rest.find(MARK) else {
        return (None, line);
    };
    let bits: Vec<&str> = rest[..close].split(':').collect();
    let [start, end, flush, kind] = bits.as_slice() else {
        return (None, line);
    };
    let (Ok(start), Ok(end), Ok(flush)) = (start.parse(), end.parse(), flush.parse()) else {
        return (None, line);
    };
    let Some(kind) = kind.chars().next() else {
        return (None, line);
    };
    (
        Some(Mark {
            start,
            end,
            flush,
            kind,
        }),
        &rest[close + MARK.len_utf8()..],
    )
}

struct Lines {
    text: String,
    starts: Vec<usize>,
}

impl Lines {
    fn new(source: &str) -> Self {
        Self {
            text: source.to_string(),
            starts: std::iter::once(0)
                .chain(
                    source
                        .char_indices()
                        .filter_map(|(i, c)| (c == '\n').then_some(i + 1)),
                )
                .collect(),
        }
    }

    /// Whether the comment written here follows code on its own line, which is
    /// what makes a comment belong beside that line rather than above the
    /// next one.
    fn trails_code(&self, offset: u32) -> bool {
        let start = self.starts[self.line_of(offset)];
        self.text[start..offset as usize]
            .chars()
            .any(|ch| !ch.is_whitespace())
    }

    /// The exact text written at a span, when it falls inside the source.
    fn source_at(&self, span: Span) -> Option<&str> {
        let start = span.start as usize;
        let end = start.checked_add(span.len as usize)?;
        self.text.get(start..end)
    }

    fn line_of(&self, offset: u32) -> usize {
        self.starts
            .partition_point(|start| *start <= offset as usize)
            - 1
    }

    /// How far into its line the offset sits, in bytes.
    fn column_of(&self, offset: u32) -> usize {
        let start = self.starts[self.line_of(offset)];
        offset as usize - start
    }

    /// Where the first line holding nothing at all begins between two offsets,
    /// which is the blank line the program left between two of its lines.
    fn blank_between(&self, after: u32, before: u32) -> Option<u32> {
        let first = self.line_of(after) + 1;
        let last = self.line_of(before);
        (first..last).find_map(|line| {
            let start = self.starts[line];
            let stop = self
                .starts
                .get(line + 1)
                .copied()
                .unwrap_or(self.text.len());
            self.text[start..stop]
                .trim_end_matches(['\n', '\r'])
                .chars()
                .all(|ch| ch.is_whitespace())
                .then_some(start as u32)
        })
    }
}

/// A `/* */` keeps every line it was given. The block is moved so its first
/// line sits at the indentation of the code around it, and the lines beneath
/// it keep the place they had beside the `/*` that opened it.
fn set_block_down(text: &str, at: u32, flush: usize, lines: &Lines, out: &mut Vec<String>) {
    let written = lines.column_of(at);
    let wants = pad(flush).len();
    for (index, line) in text.lines().enumerate() {
        let body = line.trim_start();
        if body.is_empty() {
            out.push(String::new());
            continue;
        }
        if index == 0 {
            out.push(format!("{}{body}", pad(flush)));
            continue;
        }
        let beside =
            (wants as isize + body_start(line) as isize - written as isize).max(0) as usize;
        out.push(format!("{}{body}", " ".repeat(beside)));
    }
}

fn body_start(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn set_down(
    comment: &Comment,
    flush: usize,
    previous: Option<(u32, u32, char)>,
    descending: bool,
    lines: &Lines,
    out: &mut Vec<String>,
    lost: &mut Vec<Span>,
) {
    let text = comment.text.trim_end();
    let buried = !descending
        && previous.is_some_and(|(start, end, kind)| {
            kind == 'l' && comment.span.start >= start && comment.span.start < end
        });
    if buried {
        lost.push(comment.span);
        return;
    }
    if comment.is_block() && text.contains('\n') {
        set_block_down(text, comment.span.start, flush, lines, out);
        return;
    }
    if lines.trails_code(comment.span.start) {
        if let Some(last) = out.last_mut() {
            if !last.trim().is_empty() {
                last.push(' ');
                last.push_str(text);
                return;
            }
        }
    }
    out.push(format!("{}{text}", pad(flush)));
}

fn place(laced: String, comments: &[Comment], source: &str) -> Formatted {
    let lines = Lines::new(source);
    let mut parts: Vec<&str> = laced.split('\n').collect();
    if parts.last() == Some(&"") {
        parts.pop();
    }
    let mut out: Vec<String> = Vec::new();
    let mut open: Vec<(u32, u32)> = Vec::new();
    let mut previous: Option<(u32, u32, char)> = None;
    let mut next = 0;
    let mut lost = Vec::new();
    for raw in parts {
        let (mark, rest) = take_mark(raw);
        if let Some(mark) = &mark {
            let descending = previous.is_some_and(|(_, end, _)| mark.start < end);
            while next < comments.len() && comments[next].span.start < mark.start {
                set_down(
                    &comments[next],
                    mark.flush,
                    previous,
                    descending,
                    &lines,
                    &mut out,
                    &mut lost,
                );
                next += 1;
            }
            if mark.kind == 'b' {
                if out.last().is_some_and(|last| !last.trim().is_empty()) {
                    out.push(String::new());
                }
                continue;
            }
            while open.last().is_some_and(|(_, end)| *end <= mark.start) {
                open.pop();
            }
            open.push((mark.start, mark.end));
            previous = Some((mark.start, mark.end, mark.kind));
        }
        if mark.is_some() && rest.is_empty() {
            continue;
        }
        out.push(rest.to_string());
    }
    while next < comments.len() {
        set_down(
            &comments[next],
            0,
            previous,
            false,
            &lines,
            &mut out,
            &mut lost,
        );
        next += 1;
    }
    if !lost.is_empty() {
        return Formatted {
            text: source.to_string(),
            lost,
        };
    }
    Formatted {
        text: if out.is_empty() {
            String::new()
        } else {
            format!("{}\n", out.join("\n"))
        },
        lost,
    }
}

pub fn format(program: &Program, comments: &[Comment], source: &str) -> Formatted {
    let printer = Printer {
        lines: &Lines::new(source),
    };
    let mut out = String::new();
    if let Some(package) = &program.package {
        out.push_str(&opener(package.span, 0));
        out.push_str(&format!("package {}\n", package.name));
    }
    for import in &program.imports {
        out.push_str(&opener(import.span, 0));
        out.push_str(&format!("import {}\n", said(import)));
    }
    for decl in &program.decls {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&printer.decl(decl, 0));
        out.push('\n');
    }
    place(out, comments, source)
}

/// How an import is written back out: the name it names, and the name it
/// binds when `as` wrote one.
fn said(import: &Import) -> String {
    match &import.alias {
        Some(alias) => format!("{} as {}", import.package, alias.name),
        None => import.package.clone(),
    }
}

struct Printer<'a> {
    lines: &'a Lines,
}

/// An argument list as an `impl` header writes it: the name a reader would
/// put between backticks, in brackets.
fn spelled_arguments(args: &[Type]) -> String {
    if args.is_empty() {
        return String::new();
    }
    format!(
        "<{}>",
        args.iter()
            .map(Type::spelled)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn pad(level: usize) -> String {
    "    ".repeat(level)
}

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match escaped(ch) {
            Some(sequence) => out.push_str(sequence),
            None => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// What a character of a text is written as where the escapes are read. A brace
/// is not among them: in an interpolated text a brace stands for itself twice
/// over.
fn escaped(ch: char) -> Option<&'static str> {
    Some(match ch {
        '"' => "\\\"",
        '\\' => "\\\\",
        '\n' => "\\n",
        '\t' => "\\t",
        '\r' => "\\r",
        '\0' => "\\0",
        _ => return None,
    })
}

/// A text written between `#` marks: the text as it stands, closed by a quote
/// and the marks written at the opening. A text holding a quote of its own
/// wants one mark more than the longest run of `#` written after a quote, and
/// none at all until it holds one.
fn raw_literal(prefix: &str, marks: u32, text: &str) -> String {
    let written = hash_marks(marks.max(marks_for(text)));
    format!("{prefix}{written}\"{text}\"{written}")
}

fn marks_for(text: &str) -> u32 {
    let bytes = text.as_bytes();
    let mut needed = 0u32;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'"' {
            index += 1;
            continue;
        }
        let mut run = 0u32;
        index += 1;
        while index < bytes.len() && bytes[index] == b'#' {
            run += 1;
            index += 1;
        }
        needed = needed.max(run + 1);
    }
    needed
}

fn char_literal(value: char) -> String {
    let body = match value {
        '\'' => "\\'",
        '\\' => "\\\\",
        '\n' => "\\n",
        '\t' => "\\t",
        '\r' => "\\r",
        '\0' => "\\0",
        other => return format!("'{other}'"),
    };
    format!("'{body}'")
}

fn float_literal(value: f64) -> String {
    let text = format!("{value}");
    if text.contains('.') || text.contains('e') || text.contains("inf") || text.contains("NaN") {
        text
    } else {
        format!("{text}.0")
    }
}

fn interpolation(printer: &Printer<'_>, parts: &[InterpolationPart], marks: u32) -> String {
    // The marks the program wrote are the marks it gets back: a text that wears
    // none ends at the first quote on its line, so every quote it holds is
    // escaped, and one written between `#` keeps the quotes it was given.
    let mut body = String::new();
    for part in parts {
        match part {
            InterpolationPart::Text(text) => {
                for ch in text.chars() {
                    match ch {
                        '{' | '}' => {
                            body.push(ch);
                            body.push(ch);
                        }
                        other if marks == 0 => match escaped(other) {
                            Some(sequence) => body.push_str(sequence),
                            None => body.push(other),
                        },
                        other => body.push(other),
                    }
                }
            }
            InterpolationPart::Hole { written, .. } => match written {
                Some(expr) => body.push_str(&format!("{{{}}}", printer.expr(expr, 0))),
                None => body.push_str("{}"),
            },
        }
    }
    let written = if marks == 0 {
        String::new()
    } else {
        hash_marks(marks.max(marks_for(&body)))
    };
    format!("${written}\"{body}\"{written}")
}

fn setup_text(entry: &CSetup) -> String {
    match entry {
        CSetup::Include { header, .. } => format!("include: \"{header}\""),
        CSetup::Link { library, .. } => format!("link: \"{library}\""),
        CSetup::Flag { flag, .. } => format!("flag: \"{flag}\""),
        CSetup::PkgConfig { package, .. } => format!("pkg_config: \"{package}\""),
        CSetup::Define { name, value, .. } => {
            format!("define: \"{name}\" = \"{value}\"")
        }
    }
}

fn type_arguments(printer: &Printer<'_>, args: &[Type]) -> String {
    if args.is_empty() {
        return String::new();
    }
    format!(
        "<{}>",
        args.iter()
            .map(|arg| printer.ty(arg))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

impl Printer<'_> {
    /// `private `, when the declaration kept itself to its own package.
    fn private(&self, is_private: bool) -> String {
        if is_private {
            "private ".to_string()
        } else {
            String::new()
        }
    }

    fn decl(&self, decl: &Decl, level: usize) -> String {
        if matches!(decl, Decl::Fn(_)) {
            return self.decl_text(decl, level);
        }
        format!(
            "{}{}",
            opener(decl.span(), level),
            self.decl_text(decl, level)
        )
    }

    fn decl_text(&self, decl: &Decl, level: usize) -> String {
        let p = pad(level);
        match decl {
            Decl::Fn(function) => self.function(function, level, false),
            Decl::Struct(decl) => {
                let head = format!(
                    "{}{}struct {}{}",
                    self.attributes_inline(&decl.attributes),
                    self.private(decl.private),
                    decl.name.name,
                    self.type_params(&decl.type_params)
                );
                if decl.fields.is_empty() {
                    return format!("{head} {{ }}");
                }
                let rows = decl
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.span,
                            format!(
                                "{}{}{}: {}{},\n",
                                leaf(field.span, level + 1),
                                pad(level + 1),
                                field.name.name,
                                self.ty(&field.ty),
                                match &field.default {
                                    Some(value) =>
                                        format!(" {}", self.assignment(value, level + 1)),
                                    None => String::new(),
                                }
                            ),
                        )
                    })
                    .collect::<Vec<_>>();
                let body = self.rows(&rows, level + 1);
                format!(
                    "{head} {{\n{body}{}{p}}}",
                    closing(decl.span.end(), level + 1)
                )
            }
            Decl::Enum(decl) => {
                let head = format!(
                    "{}{}enum {}{}",
                    self.attributes_inline(&decl.attributes),
                    self.private(decl.private),
                    decl.name.name,
                    self.type_params(&decl.type_params)
                );
                if decl.variants.is_empty() {
                    return format!("{head} {{ }}");
                }
                let rows = decl
                    .variants
                    .iter()
                    .map(|variant| {
                        let body = match &variant.body {
                            VariantBody::Empty => String::new(),
                            VariantBody::Tuple(types) => format!(
                                "({})",
                                types
                                    .iter()
                                    .map(|ty| self.ty(ty))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            VariantBody::Named(fields) => format!(
                                " {{ {} }}",
                                fields
                                    .iter()
                                    .map(|f| format!("{}: {}", f.name.name, self.ty(&f.ty)))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        };
                        (
                            variant.span,
                            format!(
                                "{}{}{}{body},\n",
                                leaf(variant.span, level + 1),
                                pad(level + 1),
                                variant.name.name
                            ),
                        )
                    })
                    .collect::<Vec<_>>();
                let body = self.rows(&rows, level + 1);
                format!(
                    "{head} {{\n{body}{}{p}}}",
                    closing(decl.span.end(), level + 1)
                )
            }
            Decl::Const(decl) => format!(
                "{}{}const {}{} = {}",
                self.attributes_inline(&decl.attributes),
                self.private(decl.private),
                decl.name.name,
                self.ty_annotation(decl.ty.as_ref()),
                self.expr(&decl.value, level)
            ),
            Decl::Global(decl) => format!(
                "{}{}global {}{}{}",
                self.attributes_inline(&decl.attributes),
                self.private(decl.private),
                decl.name.name,
                self.ty_annotation(decl.ty.as_ref()),
                decl.value
                    .as_ref()
                    .map(|value| format!(" = {}", self.expr(value, level)))
                    .unwrap_or_default()
            ),
            Decl::TypeAlias(decl) => format!(
                "{}type {}{} = {}",
                self.private(decl.private),
                decl.name.name,
                self.type_params(&decl.type_params),
                self.ty(&decl.aliased)
            ),
            Decl::Trait(decl) => {
                let marker = self.private(decl.private);
                let body = decl
                    .methods
                    .iter()
                    .map(|method| self.function(method, level + 1, !method.has_body))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if decl.methods.is_empty() {
                    return format!(
                        "{marker}trait {}{} {{ }}",
                        decl.name.name,
                        self.type_params(&decl.type_params)
                    );
                }
                format!(
                    "{marker}trait {}{} {{\n{body}\n{}{p}}}",
                    decl.name.name,
                    self.type_params(&decl.type_params),
                    closing(decl.span.end(), level + 1)
                )
            }
            Decl::Impl(decl) => {
                let params = self.type_params(&decl.type_params);
                let marker = self.private(decl.private);
                let head = match decl.trait_name.as_ref() {
                    Some(name) => format!(
                        "{marker}impl{params} {}{} for {}{}",
                        name.name,
                        spelled_arguments(&decl.trait_args),
                        decl.type_name.name,
                        spelled_arguments(&decl.type_args)
                    ),
                    None => format!(
                        "{marker}impl {}{}{}",
                        decl.type_name.name,
                        params,
                        spelled_arguments(&decl.type_args)
                    ),
                };
                if decl.methods.is_empty() {
                    return format!("{head} {{ }}");
                }
                let body = decl
                    .methods
                    .iter()
                    .map(|method| self.function(method, level + 1, false))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                format!(
                    "{head} {{\n{body}\n{}{p}}}",
                    closing(decl.span.end(), level + 1)
                )
            }
            Decl::Namespace(decl) => {
                let marker = self.private(decl.private);
                if !decl.setup.is_empty() {
                    let rows = decl
                        .setup
                        .iter()
                        .map(|entry| {
                            (
                                entry.span(),
                                format!(
                                    "{}{}{},\n",
                                    leaf(entry.span(), level + 1),
                                    pad(level + 1),
                                    setup_text(entry)
                                ),
                            )
                        })
                        .collect::<Vec<_>>();
                    let body = self.rows(&rows, level + 1);
                    return format!(
                        "{marker}c_import {} {{\n{body}{}{p}}}",
                        decl.name.name,
                        closing(decl.span.end(), level + 1)
                    );
                }
                if decl.decls.is_empty() {
                    return format!("{marker}namespace {};", decl.name.name);
                }
                let body = decl
                    .decls
                    .iter()
                    .map(|inner| self.decl(inner, level + 1))
                    .collect::<Vec<_>>()
                    .join(
                        "

",
                    );
                format!(
                    "{marker}namespace {} {{\n{body}\n{}{p}}}",
                    decl.name.name,
                    closing(decl.span.end(), level + 1)
                )
            }
            Decl::Extern(block) => {
                let attributes = self.attributes_standalone(&block.attributes, level);
                let marker = self.private(block.private);
                if block.functions.is_empty() {
                    return format!("{p}{attributes}{marker}extern \"{}\" {{ }}", block.abi);
                }
                let body = block
                    .functions
                    .iter()
                    .map(|function| self.function(function, level + 1, true))
                    .collect::<Vec<_>>()
                    .join("\n");
                format!(
                    "{p}{attributes}{marker}extern \"{}\" {{\n{body}\n{}{p}}}",
                    block.abi,
                    closing(block.span.end(), level + 1)
                )
            }
            Decl::Error { .. } => format!("{p}<error>"),
        }
    }

    fn function(&self, function: &FnDecl, level: usize, signature_only: bool) -> String {
        let p = pad(level);
        let attributes = self.attributes_standalone(&function.attributes, level);
        let marker = self.private(function.private);
        let params = function
            .params
            .iter()
            .map(|param| self.param(param))
            .collect::<Vec<_>>()
            .join(", ");
        let head = format!(
            "{attributes}{p}{marker}fn {}{}({}){}",
            function.name.name,
            self.type_params(&function.type_params),
            params,
            function
                .return_ty
                .as_ref()
                .map(|ty| format!(" -> {}", self.ty(ty)))
                .unwrap_or_default()
        );
        // An `extern "C"` block declares signatures without bodies, and the
        // grammar separates declarations with newlines, not semicolons: what
        // the printer writes must be what the parser reads.
        let mark = opener(function.span, level);
        if signature_only && !function.has_body {
            return format!("{mark}{head}");
        }
        if function.body.stmts.is_empty() {
            return format!(
                "{mark}{head} {{\n{}{p}}}",
                closing(function.body.span.end(), level + 1)
            );
        }
        format!(
            "{mark}{head} {{\n{}{}{p}}}",
            self.block(&function.body, level + 1),
            closing(function.body.span.end(), level + 1)
        )
    }

    fn param(&self, param: &Param) -> String {
        if param.name.name == "self"
            && matches!(&param.ty, Type::Named { name, args, .. } if name == "Self" && args.is_empty())
        {
            return "self".to_string();
        }
        let written = if matches!(&param.ty, Type::Infer { .. }) {
            param.name.name.clone()
        } else {
            format!("{}: {}", param.name.name, self.ty(&param.ty))
        };
        match &param.default {
            Some(value) => format!("{written} = {}", self.expr(value, 0)),
            None => written,
        }
    }

    fn ty_annotation(&self, ty: Option<&Type>) -> String {
        ty.map(|ty| format!(": {}", self.ty(ty)))
            .unwrap_or_default()
    }

    /// ` = <value>`, the way a field's default is written after its type.
    fn assignment(&self, value: &Expr, level: usize) -> String {
        format!("= {}", self.expr(value, level))
    }

    fn type_params(&self, params: &[TypeParam]) -> String {
        if params.is_empty() {
            return String::new();
        }
        let inner = params
            .iter()
            .map(|param| {
                let keyword = if param.is_const { "const " } else { "" };
                let bounds = if param.bounds.is_empty() {
                    String::new()
                } else {
                    format!(
                        ": {}",
                        param
                            .bounds
                            .iter()
                            .map(|bound| bound.name.clone())
                            .collect::<Vec<_>>()
                            .join(" + ")
                    )
                };
                match &param.ty {
                    Some(ty) => {
                        format!("{keyword}{}: {}{bounds}", param.name.name, self.ty(ty))
                    }
                    None => format!("{keyword}{}{bounds}", param.name.name),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("<{inner}>")
    }

    fn attribute(&self, attribute: &Attribute) -> String {
        if attribute.arguments.is_empty() {
            return format!("#[{}]", attribute.name);
        }
        let arguments = attribute
            .arguments
            .iter()
            .map(|argument| match argument {
                AttributeArgument::Literal(text) => {
                    if text.parse::<i128>().is_ok() {
                        text.clone()
                    } else {
                        quote(text)
                    }
                }
                AttributeArgument::Named(name, value) => {
                    if value.parse::<i128>().is_ok() {
                        format!("{name} = {value}")
                    } else {
                        format!("{name} = {}", quote(value))
                    }
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("#[{}({arguments})]", attribute.name)
    }

    fn attributes_standalone(&self, attributes: &[Attribute], level: usize) -> String {
        attributes
            .iter()
            .map(|attribute| format!("{}{}\n", pad(level), self.attribute(attribute)))
            .collect()
    }

    fn attributes_inline(&self, attributes: &[Attribute]) -> String {
        if attributes.is_empty() {
            return String::new();
        }
        format!(
            "{} ",
            attributes
                .iter()
                .map(|attribute| self.attribute(attribute))
                .collect::<Vec<_>>()
                .join(" ")
        )
    }

    fn ty(&self, ty: &Type) -> String {
        match ty {
            Type::Named { name, args, .. } => format!("{name}{}", type_arguments(self, args)),
            Type::Pointer { pointee, .. } => format!("*{}", self.ty(pointee)),
            Type::Slice { element, .. } => format!("[]{}", self.ty(element)),
            Type::Array { element, len, .. } => {
                format!("[{}, {}]", self.ty(element), self.expr(len, 0))
            }
            Type::Tuple { elements, .. } => format!(
                "({})",
                elements
                    .iter()
                    .map(|ty| self.ty(ty))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Type::Function {
                params, return_ty, ..
            } => format!(
                "fn({}){}",
                params
                    .iter()
                    .map(|ty| self.ty(ty))
                    .collect::<Vec<_>>()
                    .join(", "),
                return_ty
                    .as_ref()
                    .map(|ty| format!(" -> {}", self.ty(ty)))
                    .unwrap_or_default()
            ),
            Type::ConstArgument { value, .. } => self.expr(value, 0),
            Type::ImplTrait { bounds, .. } => format!(
                "impl {}",
                bounds
                    .iter()
                    .map(|bound| bound.name.clone())
                    .collect::<Vec<_>>()
                    .join(" + ")
            ),
            Type::Infer { .. } => "".to_string(),
            Type::Error { .. } => "<error>".to_string(),
        }
    }

    /// One line per row, with the blank line the program left between two of
    /// them kept in place: the rows are already written, and each carries the
    /// piece of source it stands for.
    fn rows(&self, rows: &[(Span, String)], flush: usize) -> String {
        let mut out = String::new();
        let mut above: Option<u32> = None;
        for (span, line) in rows {
            if let Some(blank) = above.and_then(|end| self.lines.blank_between(end, span.start)) {
                out.push_str(&blank_mark(blank, flush));
            }
            out.push_str(line);
            above = Some(span.end());
        }
        out
    }

    fn block(&self, block: &Block, level: usize) -> String {
        let rows = block
            .stmts
            .iter()
            .map(|stmt| {
                (
                    stmt.span(),
                    format!("{}{}\n", leaf(stmt.span(), level), self.stmt(stmt, level)),
                )
            })
            .collect::<Vec<_>>();
        self.rows(&rows, level)
    }

    fn stmt(&self, stmt: &Stmt, level: usize) -> String {
        let p = pad(level);
        match stmt {
            Stmt::Binding {
                name, ty, value, ..
            } => {
                let suffix = match (ty, value) {
                    (Some(ty), Some(value)) => {
                        format!(": {} = {}", self.ty(ty), self.expr(value, level))
                    }
                    (Some(ty), None) => format!(": {}", self.ty(ty)),
                    (None, Some(value)) => format!(" := {}", self.expr(value, level)),
                    (None, None) => String::new(),
                };
                format!("{p}{}{suffix}", name.name)
            }
            Stmt::Assign {
                target, op, value, ..
            } => {
                format!(
                    "{p}{} {} {}",
                    self.expr(target, level),
                    op.symbol(),
                    self.expr(value, level)
                )
            }
            Stmt::Expr { expr, .. } => format!("{p}{}", self.expr(expr, level)),
            Stmt::Return { value, .. } => format!(
                "{p}return{}",
                value
                    .as_ref()
                    .map(|value| format!(" {}", self.expr(value, level)))
                    .unwrap_or_default()
            ),
            Stmt::Break { .. } => format!("{p}break"),
            Stmt::Continue { .. } => format!("{p}continue"),
            Stmt::Defer { stmt, .. } => format!("{p}defer {}", self.stmt(stmt, level).trim_start()),
            Stmt::Block { block, .. } => format!("{p}{{\n{}{p}}}", self.block(block, level + 1)),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let mut out = format!(
                    "{p}if {} {{\n{}",
                    self.condition(cond, level),
                    self.block(then_branch, level + 1)
                );
                out.push_str(&format!("{p}}}"));
                let mut current = else_branch.as_deref();
                while let Some(Stmt::If {
                    cond,
                    then_branch,
                    else_branch,
                    ..
                }) = current
                {
                    out.push_str(&format!(
                        " else if {} {{\n{}{p}}}",
                        self.condition(cond, level),
                        self.block(then_branch, level + 1)
                    ));
                    current = else_branch.as_deref();
                }
                if let Some(other) = current {
                    match other {
                        Stmt::Block { block, .. } => {
                            out.push_str(&format!(
                                " else {{\n{}{p}}}",
                                self.block(block, level + 1)
                            ));
                        }
                        other => {
                            out.push_str(&format!(
                                " else {}",
                                self.stmt(other, level).trim_start()
                            ));
                        }
                    }
                }
                out
            }
            Stmt::Loop { body, .. } => {
                format!("{p}loop {{\n{}{p}}}", self.block(body, level + 1))
            }
            Stmt::For { kind, body, .. } => {
                let head = match kind {
                    ForKind::Condition { cond } => {
                        format!("{p}for {} {{", self.condition(cond, level))
                    }
                    ForKind::ThreeClause { init, cond, step } => format!(
                        "{p}for {}, {}, {} {{",
                        self.stmt(init, level).trim_start(),
                        self.expr(cond, level),
                        self.stmt(step, level).trim_start()
                    ),
                    ForKind::In {
                        index,
                        value,
                        iterable,
                    } => format!(
                        "{p}for {}{} in {} {{",
                        index
                            .as_ref()
                            .map(|index| format!("{}, ", index.name))
                            .unwrap_or_default(),
                        value.name,
                        self.expr(iterable, level)
                    ),
                };
                format!("{head}\n{}{p}}}", self.block(body, level + 1))
            }
            Stmt::Match {
                subject,
                arms,
                span,
            } => {
                format!(
                    "{p}{}",
                    self.match_expression(subject, arms, level, span.end())
                )
            }
            Stmt::Error { .. } => format!("{p}<error>"),
        }
    }

    fn match_expression(
        &self,
        subject: &Expr,
        arms: &[MatchArm],
        level: usize,
        end: u32,
    ) -> String {
        let rows = arms
            .iter()
            .map(|arm| {
                (
                    arm.span,
                    format!(
                        "{}{}{},\n",
                        leaf(arm.span, level + 1),
                        pad(level + 1),
                        self.arm(arm, level + 1)
                    ),
                )
            })
            .collect::<Vec<_>>();
        let body = self.rows(&rows, level + 1);
        format!(
            "match {} {{\n{body}{}{}}}",
            self.expr(subject, level),
            closing(end, level + 1),
            pad(level)
        )
    }

    fn arm(&self, arm: &MatchArm, level: usize) -> String {
        let guard = arm
            .guard
            .as_ref()
            .map(|guard| format!(" if {}", self.expr(guard, level)))
            .unwrap_or_default();
        let body = match &arm.body {
            MatchBody::Expr(expr) => self.expr(expr, level),
            MatchBody::Block(block) => {
                format!("{{\n{}{}}}", self.block(block, level + 1), pad(level))
            }
            MatchBody::Stmt(stmt) => self.stmt(stmt, level).trim_start().to_string(),
        };
        format!("{}{guard} => {body}", self.pattern(&arm.pattern))
    }

    fn pattern(&self, pattern: &Pattern) -> String {
        match pattern {
            Pattern::Wildcard { .. } => "_".to_string(),
            Pattern::Else { .. } => "else".to_string(),
            Pattern::Name { name, .. } => name.name.clone(),
            Pattern::Literal { value, .. } => self.expr(value, 0),
            Pattern::Path {
                qualifier, name, ..
            } => format!("{qualifier}::{name}"),
            Pattern::Tuple {
                qualifier,
                name,
                elements,
                ..
            } => format!(
                "{}{name}({})",
                qualifier
                    .as_ref()
                    .map(|q| format!("{q}::"))
                    .unwrap_or_default(),
                elements
                    .iter()
                    .map(|element| self.pattern(element))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Pattern::Struct {
                qualifier,
                name,
                fields,
                rest,
                ..
            } => {
                let mut written = fields
                    .iter()
                    .map(|field| match field {
                        FieldPattern::Shorthand { name, .. } => name.name.clone(),
                        FieldPattern::Nested { name, pattern, .. } => {
                            format!("{}: {}", name.name, self.pattern(pattern))
                        }
                    })
                    .collect::<Vec<_>>();
                if *rest {
                    written.push("..".to_string());
                }
                format!(
                    "{}{name} {{ {} }}",
                    qualifier
                        .as_ref()
                        .map(|q| format!("{q}::"))
                        .unwrap_or_default(),
                    written.join(", ")
                )
            }
            Pattern::Range {
                start,
                end,
                inclusive,
                ..
            } => format!(
                "{}{}{}",
                self.pattern(start),
                if *inclusive { "..=" } else { ".." },
                self.pattern(end)
            ),
            Pattern::Or { alternatives, .. } => alternatives
                .iter()
                .map(|alternative| self.pattern(alternative))
                .collect::<Vec<_>>()
                .join(" | "),
            Pattern::Error { .. } => "<error>".to_string(),
        }
    }

    fn condition(&self, cond: &Expr, level: usize) -> String {
        match cond {
            Expr::CondBinding { pattern, value, .. } => {
                format!("{} := {}", self.pattern(pattern), self.expr(value, level))
            }
            other => self.expr(other, level),
        }
    }

    fn block_expression(&self, expr: &Expr, level: usize) -> String {
        match expr {
            Expr::Block { block, .. } => {
                if block.stmts.is_empty() {
                    return "{}".to_string();
                }
                format!("{{\n{}{}}}", self.block(block, level + 1), pad(level))
            }
            other => format!("{{ {} }}", self.expr(other, level)),
        }
    }

    fn if_expression(
        &self,
        cond: &Expr,
        then_arm: &Expr,
        else_arm: Option<&Expr>,
        level: usize,
    ) -> String {
        let mut out = format!(
            "if {} {}",
            self.condition(cond, level),
            self.block_expression(then_arm, level)
        );
        let mut current = else_arm;
        while let Some(arm) = current {
            match arm {
                Expr::If {
                    cond,
                    then_arm,
                    else_arm,
                    ..
                } => {
                    out.push_str(&format!(
                        " else if {} {}",
                        self.condition(cond, level),
                        self.block_expression(then_arm, level)
                    ));
                    current = else_arm.as_deref();
                }
                other => {
                    out.push_str(&format!(" else {}", self.block_expression(other, level)));
                    current = None;
                }
            }
        }
        out
    }

    /// A number as it was written, so `0xFF`, `1_000`, and `1e9` keep their
    /// shape; a number not read from the source falls back to its value.
    fn number(&self, span: Span, written: impl FnOnce() -> String) -> String {
        match self.lines.source_at(span) {
            Some(text)
                if text.starts_with(|c: char| c.is_ascii_digit())
                    && !text.contains(char::is_whitespace) =>
            {
                text.to_string()
            }
            _ => written(),
        }
    }

    fn expr(&self, expr: &Expr, level: usize) -> String {
        match expr {
            Expr::Int { value, span, .. } => self.number(*span, || value.to_string()),
            Expr::Float { value, span, .. } => self.number(*span, || float_literal(*value)),
            Expr::Str { text, kind, .. } => match kind {
                StrKind::Utf8 => quote(text),
                StrKind::Raw(marks) => raw_literal("r", *marks, text),
                StrKind::CString(0) => format!("c{}", quote(text)),
                StrKind::CString(marks) => raw_literal("c", *marks, text),
            },
            Expr::Char { value, .. } => char_literal(*value),
            Expr::Bool { value, .. } => value.to_string(),
            Expr::Ident { name, .. } => name.clone(),
            Expr::Call { callee, args, .. } => format!(
                "{}({})",
                self.expr(callee, level),
                args.iter()
                    .map(|arg| self.expr(arg, level))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Expr::NamedArg { name, value, .. } => {
                format!("{}={}", name.name, self.expr(value, level))
            }
            Expr::Field { base, name, .. } => {
                format!("{}.{}", self.expr(base, level), name.name)
            }
            Expr::Index { base, index, .. } => {
                format!("{}[{}]", self.expr(base, level), self.expr(index, level))
            }
            Expr::Range {
                start,
                end,
                inclusive,
                ..
            } => format!(
                "{}{}{}",
                start
                    .as_ref()
                    .map(|start| self.expr(start, level))
                    .unwrap_or_default(),
                if *inclusive { "..=" } else { ".." },
                end.as_ref()
                    .map(|end| self.expr(end, level))
                    .unwrap_or_default()
            ),
            Expr::Member { base, index, .. } => {
                format!("{}.{}", self.expr(base, level), index)
            }
            Expr::Tuple { elements, .. } => {
                let spelled: Vec<String> = elements
                    .iter()
                    .map(|element| self.expr(element, level))
                    .collect();
                if spelled.len() == 1 {
                    format!("({},)", spelled[0])
                } else {
                    format!("({})", spelled.join(", "))
                }
            }
            Expr::ArrayLiteral { elements, .. } => format!(
                "[{}]",
                elements
                    .iter()
                    .map(|element| self.expr(element, level))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Expr::RepeatedArray { value, len, .. } => {
                format!("[{} # {}]", self.expr(value, level), self.expr(len, level))
            }
            Expr::Path {
                qualifier,
                name,
                args,
                ..
            } => {
                let spelled = if qualifier.is_empty() {
                    name.clone()
                } else {
                    format!("{qualifier}::{name}")
                };
                format!("{spelled}{}", type_arguments(self, args))
            }
            Expr::StructLiteral {
                name, args, fields, ..
            } => {
                let head = format!("{name}{}", type_arguments(self, args));
                if fields.is_empty() {
                    return format!("{head} {{ }}");
                }
                format!(
                    "{head} {{ {} }}",
                    fields
                        .iter()
                        .map(|(field, value)| format!(
                            "{}: {}",
                            field.name,
                            self.expr(value, level)
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            Expr::CondBinding { pattern, value, .. } => {
                format!("{} := {}", self.pattern(pattern), self.expr(value, level))
            }
            Expr::Match {
                subject,
                arms,
                span,
            } => self.match_expression(subject, arms, level, span.end()),
            Expr::InterpString { parts, marks, .. } => interpolation(self, parts, *marks),
            Expr::If {
                cond,
                then_arm,
                else_arm,
                ..
            } => self.if_expression(cond, then_arm, else_arm.as_deref(), level),
            Expr::Block { .. } => self.block_expression(expr, level),
            Expr::FnLit {
                params,
                return_ty,
                body,
                ..
            } => {
                let params = params
                    .iter()
                    .map(|param| self.param(param))
                    .collect::<Vec<_>>()
                    .join(", ");
                let answer = return_ty
                    .as_ref()
                    .map(|ty| format!(" -> {}", self.ty(ty)))
                    .unwrap_or_default();
                if body.stmts.is_empty() {
                    return format!("fn ({params}){answer} {{}}");
                }
                format!(
                    "fn ({params}){answer} {{\n{}{}}}",
                    self.block(body, level + 1),
                    pad(level)
                )
            }
            Expr::Unary { op, operand, .. } => {
                format!("{}{}", op.symbol(), self.expr(operand, level))
            }
            Expr::Binary { op, lhs, rhs, .. } => format!(
                "{} {} {}",
                self.expr(lhs, level),
                op.symbol(),
                self.expr(rhs, level)
            ),
            Expr::Cast { value, target, .. } => {
                format!("{} as {}", self.expr(value, level), self.ty(target))
            }
            Expr::Try { operand, .. } => format!("{}?", self.expr(operand, level)),
            Expr::Chain { source, rest, .. } => {
                let reached = self.expr(rest, level);
                // The value `.?` reaches for renders as nothing, so the rest
                // of the chain begins with the `.` or `[` that follows it.
                format!(
                    "{}.?{}",
                    self.expr(source, level),
                    reached.strip_prefix('.').unwrap_or(reached.as_str())
                )
            }
            Expr::Held { .. } => String::new(),
            Expr::Coalesce {
                held, otherwise, ..
            } => format!(
                "{} ?? {}",
                self.expr(held, level),
                self.expr(otherwise, level)
            ),
            Expr::TypeLit { ty, .. } => self.ty(ty),
            Expr::Paren { inner, .. } => format!("({})", self.expr(inner, level)),
            Expr::Error { .. } => "<error>".to_string(),
        }
    }
}
