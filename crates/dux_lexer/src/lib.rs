use dux_diag::Diagnostic;
use dux_source::{FileId, SourceMap, Span};

pub use dux_diag::code::{
    BAD_ESCAPE as CODE_BAD_ESCAPE, NUMBER_OUT_OF_RANGE as CODE_NUMBER_OUT_OF_RANGE,
    UNEXPECTED_CHAR as CODE_UNEXPECTED_CHAR, UNEXPECTED_TOKEN as CODE_UNEXPECTED_TOKEN,
    UNTERMINATED_COMMENT as CODE_UNTERMINATED_COMMENT,
    UNTERMINATED_STRING as CODE_UNTERMINATED_STRING,
};

/// The escapes every text that reads them shares — `".."`, `c".."`, `$".."` and
/// `'..'`. A text written between `#` marks reads none of them.
pub const ESCAPES: &str =
    "the escapes are `\\n`, `\\t`, `\\r`, `\\0`, `\\\\`, `\\\"`, `\\'` and `\\$`";

/// What the character written after a `\` stands for. Nothing is what a text
/// that does not know the escape says.
pub fn escape_of(after: u8) -> Option<char> {
    Some(match after {
        b'n' => '\n',
        b't' => '\t',
        b'r' => '\r',
        b'0' => '\0',
        b'\\' => '\\',
        b'"' => '"',
        b'\'' => '\'',
        b'$' => '$',
        _ => return None,
    })
}

/// The `#` marks written between a prefix and a text's quotes: `r".."` wears
/// none, `r#".."#` wears one, and the count says what closes the text.
pub fn hash_marks(marks: u32) -> String {
    "#".repeat(marks as usize)
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Keyword {
    Package,
    Import,
    Private,
    Fn,
    Struct,
    Enum,
    Type,
    Const,
    Global,
    Impl,
    /// `trait` opens a set of methods a type can implement (D39).
    Trait,
    /// `Self` names the type a `trait` or `impl` is about. It is a word of the
    /// grammar inside those bodies and nowhere else, but it is reserved
    /// everywhere so a declaration can never be named `Self`.
    SelfType,
    /// `dyn` is reserved for the trait objects this build does not have: a
    /// program that writes it is refused by name rather than read as a type.
    Dyn,
    Union,
    Namespace,
    /// `c_import` opens the block that reads a C header and names the
    /// namespace its declarations answer to.
    CImport,
    Extern,
    If,
    Else,
    /// `while` has no grammar of its own — a loop over a condition is
    /// `for cond { }` — and the word stays reserved so a program that still
    /// writes it is refused by name rather than read as an identifier.
    While,
    For,
    In,
    Loop,
    Break,
    Continue,
    Defer,
    Match,
    Return,
    As,
    When,
    True,
    False,
}

impl Keyword {
    pub fn from_ident(text: &str) -> Option<Keyword> {
        Some(match text {
            "package" => Keyword::Package,
            "import" => Keyword::Import,
            "private" => Keyword::Private,
            "fn" => Keyword::Fn,
            "struct" => Keyword::Struct,
            "enum" => Keyword::Enum,
            "type" => Keyword::Type,
            "const" => Keyword::Const,
            "global" => Keyword::Global,
            "impl" => Keyword::Impl,
            "trait" => Keyword::Trait,
            "Self" => Keyword::SelfType,
            "dyn" => Keyword::Dyn,
            "union" => Keyword::Union,
            "namespace" => Keyword::Namespace,
            "c_import" => Keyword::CImport,
            "extern" => Keyword::Extern,
            "if" => Keyword::If,
            "else" => Keyword::Else,
            "while" => Keyword::While,
            "for" => Keyword::For,
            "in" => Keyword::In,
            "loop" => Keyword::Loop,
            "break" => Keyword::Break,
            "continue" => Keyword::Continue,
            "defer" => Keyword::Defer,
            "match" => Keyword::Match,
            "return" => Keyword::Return,
            "as" => Keyword::As,
            "when" => Keyword::When,
            "true" => Keyword::True,
            "false" => Keyword::False,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Keyword::Package => "package",
            Keyword::Import => "import",
            Keyword::Private => "private",
            Keyword::Fn => "fn",
            Keyword::Struct => "struct",
            Keyword::Enum => "enum",
            Keyword::Type => "type",
            Keyword::Const => "const",
            Keyword::Global => "global",
            Keyword::Impl => "impl",
            Keyword::Trait => "trait",
            Keyword::SelfType => "Self",
            Keyword::Dyn => "dyn",
            Keyword::Union => "union",
            Keyword::Namespace => "namespace",
            Keyword::CImport => "c_import",
            Keyword::Extern => "extern",
            Keyword::If => "if",
            Keyword::Else => "else",
            Keyword::While => "while",
            Keyword::For => "for",
            Keyword::In => "in",
            Keyword::Loop => "loop",
            Keyword::Break => "break",
            Keyword::Continue => "continue",
            Keyword::Defer => "defer",
            Keyword::Match => "match",
            Keyword::Return => "return",
            Keyword::As => "as",
            Keyword::When => "when",
            Keyword::True => "true",
            Keyword::False => "false",
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Punct {
    ColonEq,
    ColonColon,
    FatArrow,
    Arrow,
    EqEq,
    NotEq,
    Le,
    Ge,
    DotDotEq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    PipeEq,
    AmpEq,
    CaretEq,
    ShlEq,
    ShrEq,
    AndAnd,
    OrOr,
    Colon,
    Semicolon,
    Comma,
    DotDot,
    Dot,
    Pipe,
    Amp,
    Caret,
    Shl,
    Shr,
    Tilde,
    Star,
    Plus,
    Minus,
    Slash,
    Percent,
    Bang,
    Lt,
    Gt,
    Assign,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Hash,
    Question,
    /// `??`: what to stand in when an `Option` holds nothing.
    QuestionQuestion,
}

impl Punct {
    pub fn as_str(self) -> &'static str {
        match self {
            Punct::ColonEq => ":=",
            Punct::ColonColon => "::",
            Punct::FatArrow => "=>",
            Punct::Arrow => "->",
            Punct::EqEq => "==",
            Punct::NotEq => "!=",
            Punct::Le => "<=",
            Punct::Ge => ">=",
            Punct::DotDotEq => "..=",
            Punct::PlusEq => "+=",
            Punct::MinusEq => "-=",
            Punct::StarEq => "*=",
            Punct::SlashEq => "/=",
            Punct::PercentEq => "%=",
            Punct::PipeEq => "|=",
            Punct::AmpEq => "&=",
            Punct::CaretEq => "^=",
            Punct::ShlEq => "<<=",
            Punct::ShrEq => ">>=",
            Punct::AndAnd => "&&",
            Punct::OrOr => "||",
            Punct::Colon => ":",
            Punct::Semicolon => ";",
            Punct::Comma => ",",
            Punct::DotDot => "..",
            Punct::Dot => ".",
            Punct::Pipe => "|",
            Punct::Amp => "&",
            Punct::Caret => "^",
            Punct::Shl => "<<",
            Punct::Shr => ">>",
            Punct::Tilde => "~",
            Punct::Star => "*",
            Punct::Plus => "+",
            Punct::Minus => "-",
            Punct::Slash => "/",
            Punct::Percent => "%",
            Punct::Bang => "!",
            Punct::Lt => "<",
            Punct::Gt => ">",
            Punct::Assign => "=",
            Punct::LParen => "(",
            Punct::RParen => ")",
            Punct::LBrace => "{",
            Punct::RBrace => "}",
            Punct::LBracket => "[",
            Punct::RBracket => "]",
            Punct::Hash => "#",
            Punct::Question => "?",
            Punct::QuestionQuestion => "??",
        }
    }

    fn assign_compound(self) -> Option<Punct> {
        Some(match self {
            Punct::PlusEq => Punct::Plus,
            Punct::MinusEq => Punct::Minus,
            Punct::StarEq => Punct::Star,
            Punct::SlashEq => Punct::Slash,
            Punct::PercentEq => Punct::Percent,
            Punct::PipeEq => Punct::Pipe,
            Punct::AmpEq => Punct::Amp,
            Punct::CaretEq => Punct::Caret,
            Punct::ShlEq => Punct::Shl,
            Punct::ShrEq => Punct::Shr,
            _ => return None,
        })
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Ident,
    Keyword(Keyword),
    Int,
    Float,
    Str,
    RawStr,
    CString,
    InterpStr,
    Char,
    Punct(Punct),
    Eof,
}

impl TokenKind {
    pub fn describe(self) -> String {
        match self {
            TokenKind::Ident => "identifier".to_string(),
            TokenKind::Keyword(k) => format!("`{}`", k.as_str()),
            TokenKind::Int => "integer literal".to_string(),
            TokenKind::Float => "float literal".to_string(),
            TokenKind::Str => "string literal".to_string(),
            TokenKind::RawStr => "raw string literal".to_string(),
            TokenKind::CString => "c-string literal".to_string(),
            TokenKind::InterpStr => "interpolated string literal".to_string(),
            TokenKind::Char => "character literal".to_string(),
            TokenKind::Punct(p) => format!("`{}`", p.as_str()),
            TokenKind::Eof => "end of input".to_string(),
        }
    }

    pub fn is_string(self) -> bool {
        matches!(
            self,
            TokenKind::Str | TokenKind::RawStr | TokenKind::CString | TokenKind::InterpStr
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Int(u128),
    Float(f64),
    Text(String),
    Char(char),
}

/// A run of comment text the grammar ignores: `//` to the end of the line, or
/// `/* */` over as many lines as it takes. The formatter is what reads these:
/// a comment belongs to the program a person wrote, and a tool that rewrites
/// the text has no business deciding the comment was worth less than the code
/// it sat next to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub span: Span,
    pub text: String,
}

impl Comment {
    pub fn text<'a>(&self, sources: &'a SourceMap) -> &'a str {
        &sources.text_of(self.span.file)[self.span.start as usize..self.span.end() as usize]
    }

    /// Whether the comment is written with `/* */`. Its own lines are the
    /// writer's business: a formatter that keeps a block comment keeps every
    /// line of it as it was written.
    pub fn is_block(&self) -> bool {
        self.text.starts_with("/*")
    }
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    pub literal: Option<Literal>,
    pub newline_before: bool,
}

impl Token {
    pub fn text<'a>(&self, sources: &'a SourceMap) -> &'a str {
        &sources.text_of(self.span.file)[self.span.start as usize..self.span.end() as usize]
    }

    pub fn text_of(&self) -> &str {
        match &self.literal {
            Some(Literal::Text(text)) => text,
            _ => "",
        }
    }

    pub fn is_keyword(&self, keyword: Keyword) -> bool {
        self.kind == TokenKind::Keyword(keyword)
    }

    pub fn is_punct(&self, punct: Punct) -> bool {
        self.kind == TokenKind::Punct(punct)
    }

    pub fn is_any_punct(&self) -> bool {
        matches!(self.kind, TokenKind::Punct(_))
    }
}

#[derive(Debug)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Lexed {
    pub fn kinds(&self) -> Vec<TokenKind> {
        self.tokens.iter().map(|t| t.kind).collect()
    }

    pub fn eof_span(&self) -> Span {
        self.tokens.last().map(|t| t.span).unwrap_or_default()
    }
}

struct Lexer<'a> {
    file: FileId,
    base: u32,
    text: &'a str,
    bytes: &'a [u8],
    cursor: usize,
    newline_before: bool,
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    diagnostics: Vec<Diagnostic>,
}

pub fn lex(sources: &SourceMap, file: FileId) -> Lexed {
    let text = sources.text_of(file);
    lex_range(sources, file, 0, text.len())
}

/// Lex a byte range of a file, keeping every span absolute. String
/// interpolation uses this to read the expression inside `{..}` without ever
/// copying it into a second file, so a diagnostic in a hole still points at the
/// line the reader wrote.
pub fn lex_range(sources: &SourceMap, file: FileId, from: usize, to: usize) -> Lexed {
    let full = sources.text_of(file);
    let from = from.min(full.len());
    let to = to.clamp(from, full.len());
    let text = &full[from..to];
    let mut lexer = Lexer {
        file,
        base: from as u32,
        text,
        bytes: text.as_bytes(),
        cursor: 0,
        newline_before: false,
        tokens: Vec::new(),
        comments: Vec::new(),
        diagnostics: Vec::new(),
    };
    lexer.run();
    Lexed {
        tokens: lexer.tokens,
        comments: lexer.comments,
        diagnostics: lexer.diagnostics,
    }
}

impl<'a> Lexer<'a> {
    fn run(&mut self) {
        loop {
            self.skip_trivia();
            let start = self.cursor;
            if self.at_end() {
                self.push(TokenKind::Eof, start, None);
                return;
            }
            self.token(start);
        }
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(b'\r') | Some(b' ') | Some(b'\t') => self.cursor += 1,
                Some(b'\n') => {
                    self.cursor += 1;
                    self.newline_before = true;
                }
                Some(b'/') if self.peek_at(1) == Some(b'/') => {
                    let start = self.cursor;
                    while self.cursor < self.bytes.len() && self.peek() != Some(b'\n') {
                        self.cursor += 1;
                    }
                    self.comments.push(Comment {
                        span: Span::new(
                            self.file,
                            self.base + start as u32,
                            (self.cursor - start) as u32,
                        ),
                        text: self.text[start..self.cursor].to_string(),
                    });
                }
                Some(b'/') if self.peek_at(1) == Some(b'*') => self.block_comment(),
                _ => return,
            }
        }
    }

    /// `/* */`, which runs over lines and may hold another `/* */` inside it.
    /// A `*/` that never arrives is reported once, at the `/*` that opened it,
    /// and everything after is treated as comment so the rest of the file can
    /// still be read.
    fn block_comment(&mut self) {
        let start = self.cursor;
        self.cursor += 2;
        let mut depth = 1usize;
        while depth > 0 {
            if self.at_end() {
                self.diagnostics.push(
                    Diagnostic::error(
                        CODE_UNTERMINATED_COMMENT,
                        "a `/* */` comment is missing its closing `*/`",
                    )
                    .with_span(Span::new(self.file, self.base + start as u32, 2))
                    .with_label("the `/*` opens here")
                    .with_help("the comment closes with `*/`: `/* a note */`"),
                );
                break;
            }
            match (self.peek(), self.peek_at(1)) {
                (Some(b'/'), Some(b'*')) => {
                    self.cursor += 2;
                    depth += 1;
                }
                (Some(b'*'), Some(b'/')) => {
                    self.cursor += 2;
                    depth -= 1;
                }
                _ => self.cursor += 1,
            }
        }
        let text = &self.text[start..self.cursor];
        if text.contains('\n') {
            self.newline_before = true;
        }
        self.comments.push(Comment {
            span: Span::new(
                self.file,
                self.base + start as u32,
                (self.cursor - start) as u32,
            ),
            text: text.to_string(),
        });
    }

    fn token(&mut self, start: usize) {
        match self.peek().unwrap() {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.ident_or_prefixed(start),
            b'0'..=b'9' => self.number(start),
            b'"' => {
                if self.at_triple_quote() {
                    self.triple_marks_gone(start, false);
                    return;
                }
                self.cursor += 1;
                self.text_body(start, TokenKind::Str, 0);
            }
            b'\'' => self.char_literal(start),
            b'$' => {
                if self.at_triple_quote_at(1) {
                    self.triple_marks_gone(start, true);
                    return;
                }
                let Some(marks) = self.marks_then_quote(1) else {
                    self.punct(start);
                    return;
                };
                self.cursor += 2 + marks as usize;
                self.interp_body(start, marks);
            }
            _ => self.punct(start),
        }
    }

    fn ident_or_prefixed(&mut self, start: usize) {
        while matches!(
            self.peek(),
            Some(b'a'..=b'z') | Some(b'A'..=b'Z') | Some(b'0'..=b'9') | Some(b'_')
        ) {
            self.cursor += 1;
        }
        let word = &self.text[start..self.cursor];
        if word.len() == 1 {
            let kind = match word {
                "r" => TokenKind::RawStr,
                "c" => TokenKind::CString,
                _ => {
                    self.push_ident(start, word);
                    return;
                }
            };
            let Some(marks) = self.marks_then_quote(0) else {
                self.push_ident(start, word);
                return;
            };
            self.cursor += 1 + marks as usize;
            self.text_body(start, kind, marks);
            return;
        }
        self.push_ident(start, word);
    }

    fn push_ident(&mut self, start: usize, word: &str) {
        let kind = Keyword::from_ident(word)
            .map(TokenKind::Keyword)
            .unwrap_or(TokenKind::Ident);
        self.push(kind, start, None);
    }

    /// The text of a `"…"`, `c"…"`, `r"…"` or `r#"…"#`: everything up to the
    /// marks that close it. A text written between `#` marks, and every `r`
    /// text, is the text exactly: a backslash is a backslash, a quote is text,
    /// and a newline inside the marks is text rather than the end of a
    /// statement. A text that wears no marks reads the escapes it knows and
    /// ends at the first quote on its line.
    fn text_body(&mut self, start: usize, kind: TokenKind, marks: u32) {
        let raw = marks > 0 || kind == TokenKind::RawStr;
        let mut value = String::new();
        loop {
            if self.at_marks(marks) {
                self.cursor += 1 + marks as usize;
                break;
            }
            match self.peek() {
                None => {
                    self.unclosed_text(start, kind, marks, raw);
                    break;
                }
                Some(b'\n') if !raw => {
                    self.diagnostic_with(
                        CODE_UNTERMINATED_STRING,
                        "a string literal is not closed before the end of the line",
                        start,
                        "a `\"` closes the text; a text that runs over lines, or holds a quote, is written `r#\"…\"#`",
                    );
                    break;
                }
                Some(b'\\') if !raw => self.escape_into(&mut value, start, false),
                Some(_) => value.push_str(self.next_utf8()),
            }
        }
        self.push(kind, start, Some(Literal::Text(value)));
    }

    /// Are the marks that close a text written here? Where a text wears no
    /// marks that is simply a quote.
    fn at_marks(&self, marks: u32) -> bool {
        self.peek() == Some(b'"')
            && (0..marks).all(|at| self.peek_at(1 + at as usize) == Some(b'#'))
    }

    fn at_triple_quote(&self) -> bool {
        self.at_triple_quote_at(0)
    }

    fn at_triple_quote_at(&self, offset: usize) -> bool {
        self.peek_at(offset) == Some(b'"')
            && self.peek_at(offset + 1) == Some(b'"')
            && self.peek_at(offset + 2) == Some(b'"')
    }

    /// Three quotes at each end held a text over lines; that spelling is gone
    /// and `#` marks do the job now. A program that still writes it is told
    /// where, and the text between the marks is read as the raw text it meant,
    /// so everything written after the mistake is still read.
    fn triple_marks_gone(&mut self, start: usize, interp: bool) {
        let (written, instead) = if interp {
            ("$\"\"\"", "$#\"…\"#")
        } else {
            ("\"\"\"", "r#\"…\"#")
        };
        self.diagnostic_with(
            CODE_UNEXPECTED_TOKEN,
            format!("`{written}` is not how a text is written"),
            start,
            format!("a text that runs over lines, or holds a quote, is written {instead}"),
        );
        self.cursor += if interp { 4 } else { 3 };
        let mut value = String::new();
        while !self.at_end() && !self.at_triple_quote() {
            value.push_str(self.next_utf8());
        }
        if self.at_triple_quote() {
            self.cursor += 3;
        } else {
            self.diagnostic_with(
                CODE_UNTERMINATED_STRING,
                format!("`{written}` is missing its closing `{written}"),
                start,
                format!("a text that runs over lines, or holds a quote, is written {instead}"),
            );
        }
        let kind = if interp {
            TokenKind::InterpStr
        } else {
            TokenKind::RawStr
        };
        self.push(kind, start, Some(Literal::Text(value)));
    }

    /// The `#` marks written between a prefix and the quote that opens a text.
    /// A text written between marks wears the same count at each end, which is
    /// what lets a quote stand inside it as text.
    fn marks_then_quote(&self, offset: usize) -> Option<u32> {
        let mut marks = 0u32;
        while self.peek_at(offset + marks as usize) == Some(b'#') {
            marks += 1;
        }
        if self.peek_at(offset + marks as usize) == Some(b'"') {
            Some(marks)
        } else {
            None
        }
    }

    fn unclosed_text(&mut self, start: usize, kind: TokenKind, marks: u32, raw: bool) {
        if !raw {
            self.diagnostic_with(
                CODE_UNTERMINATED_STRING,
                "a string literal is missing its closing `\"`",
                start,
                "the quotes close around the text: `\"hello\"`",
            );
            return;
        }
        let prefix = if kind == TokenKind::CString { "c" } else { "r" };
        let open = format!("{prefix}{}\"", hash_marks(marks));
        let close = format!("\"{}", hash_marks(marks));
        self.diagnostic_with(
            CODE_UNTERMINATED_STRING,
            format!("a raw string is missing its closing `{close}`"),
            start,
            format!("the text is written between `{open}` and `{close}`"),
        );
    }

    /// A `\` and the character after it, read into the text. In an interpolated
    /// text a brace after a `\` is a brace that meant to stand for itself, and
    /// the way to write one is to double it.
    fn escape_into(&mut self, value: &mut String, start: usize, interp: bool) {
        self.cursor += 1;
        let Some(after) = self.peek() else {
            self.diagnostic_with(
                CODE_UNTERMINATED_STRING,
                "a string literal is missing its closing `\"`",
                start,
                "the quotes close around the text: `\"hello\"`",
            );
            return;
        };
        self.cursor += 1;
        if interp && matches!(after, b'{' | b'}') {
            let brace = after as char;
            self.diagnostic_with(
                CODE_BAD_ESCAPE,
                format!("`\\{brace}` is not how a brace is written"),
                start,
                format!("a brace that stands for itself is doubled: `{brace}{brace}`"),
            );
            value.push(brace);
            value.push(brace);
            return;
        }
        match escape_of(after) {
            Some(ch) => value.push(ch),
            None => {
                value.push(after as char);
                self.diagnostic_with(
                    CODE_BAD_ESCAPE,
                    format!("`\\{}` is not an escape dux knows", after as char),
                    start,
                    ESCAPES,
                );
            }
        }
    }

    /// The text of a `$"…"` or `$#"…"#`: read like the plain spelling of the
    /// same marks, with the `{name}` holes left in it for the parser to walk.
    /// The marks are what lets a hole hold a quote, and the text run lines.
    fn interp_body(&mut self, start: usize, marks: u32) {
        let raw = marks > 0;
        let mut value = String::new();
        loop {
            if self.at_marks(marks) {
                self.cursor += 1 + marks as usize;
                break;
            }
            match self.peek() {
                None => {
                    let open = format!("${}\"", hash_marks(marks));
                    let close = format!("\"{}", hash_marks(marks));
                    self.diagnostic_with(
                        CODE_UNTERMINATED_STRING,
                        format!("an interpolated string is missing its closing `{close}`"),
                        start,
                        format!("the text is written between `{open}` and `{close}`"),
                    );
                    break;
                }
                Some(b'\n') if !raw => {
                    self.diagnostic_with(
                        CODE_UNTERMINATED_STRING,
                        "an interpolated string is not closed before the end of the line",
                        start,
                        "a `\"` closes the text; one that runs over lines, or holds a quote inside a hole, is written `$#\"…\"#`",
                    );
                    break;
                }
                Some(b'\\') if !raw => self.escape_into(&mut value, start, true),
                Some(_) => value.push_str(self.next_utf8()),
            }
        }
        self.push(TokenKind::InterpStr, start, Some(Literal::Text(value)));
    }

    fn char_literal(&mut self, start: usize) {
        self.cursor += 1;
        let mut value = '\0';
        match self.peek() {
            Some(b'\\') => {
                self.cursor += 1;
                let after = self.peek();
                if after.is_some() {
                    self.cursor += 1;
                }
                value = match after.and_then(escape_of) {
                    Some(ch) => ch,
                    None => {
                        if let Some(after) = after {
                            self.diagnostic_with(
                                CODE_BAD_ESCAPE,
                                format!("`\\{}` is not an escape dux knows", after as char),
                                start,
                                ESCAPES,
                            );
                            after as char
                        } else {
                            '\0'
                        }
                    }
                };
            }
            Some(_) => {
                value = self.next_utf8().chars().next().unwrap_or('\0');
            }
            None => {}
        }
        if self.peek() == Some(b'\'') {
            self.cursor += 1;
            self.push(TokenKind::Char, start, Some(Literal::Char(value)));
            return;
        }
        if matches!(self.peek(), Some(byte) if byte != b'\n' && byte != b'\r') {
            while matches!(self.peek(), Some(byte) if byte != b'\'' && byte != b'\n') {
                self.cursor += 1;
            }
            if self.peek() == Some(b'\'') {
                self.cursor += 1;
            }
            let written = self.text[start..self.cursor].to_string();
            self.push(TokenKind::Char, start, Some(Literal::Char(value)));
            self.diagnostic_with(
                CODE_UNTERMINATED_STRING,
                format!("`{written}` is not one character"),
                start,
                "a character is written with one mark at each end: `'a'`; a word is written in double quotes: \"ab\"",
            );
            return;
        }
        self.diagnostic_with(
            CODE_UNTERMINATED_STRING,
            "a character literal is missing its closing `'`",
            start,
            "the marks close around one character: `'a'`",
        );
        self.push(TokenKind::Char, start, Some(Literal::Char(value)));
    }

    fn number(&mut self, start: usize) {
        let hex = self.peek() == Some(b'0') && matches!(self.peek_at(1), Some(b'x') | Some(b'X'));
        let binary =
            self.peek() == Some(b'0') && matches!(self.peek_at(1), Some(b'b') | Some(b'B'));
        if hex || binary {
            let base = if hex { 16 } else { 2 };
            let spelled = if hex { "hexadecimal" } else { "binary" };
            let allowed = if hex {
                "`0-9` and `a-f`"
            } else {
                "`0` and `1`"
            };
            let sample = if hex { "0xff" } else { "0b1011" };
            let accepts: fn(u8) -> bool = if hex {
                |c| c.is_ascii_hexdigit()
            } else {
                |c| c == b'0' || c == b'1'
            };
            self.cursor += 2;
            let digits_start = self.cursor;
            self.eat_digits(accepts);
            let digits = Self::undigits(&self.text[digits_start..self.cursor]);
            if digits.is_empty() && matches!(self.peek(), Some(byte) if byte.is_ascii_alphabetic())
            {
                self.cursor += 1;
                while matches!(self.peek(), Some(byte) if byte.is_ascii_alphanumeric()) {
                    self.cursor += 1;
                }
                self.diagnostic_with(
                    CODE_NUMBER_OUT_OF_RANGE,
                    format!(
                        "`{}` holds no {spelled} digit",
                        &self.text[start..self.cursor]
                    ),
                    start,
                    format!("the digits of a {spelled} literal are {allowed}: `{sample}`"),
                );
                return self.push(TokenKind::Int, start, Some(Literal::Int(0)));
            }
            let written = self.text[start..self.cursor].to_string();
            if matches!(self.peek(), Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_') {
                let stop = self.cursor;
                while matches!(self.peek(), Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_')
                {
                    self.cursor += 1;
                }
                let tail = self.text[stop..self.cursor].to_string();
                self.diagnostic_with(
                    CODE_NUMBER_OUT_OF_RANGE,
                    format!("`{}` is not a {spelled} number", &self.text[start..self.cursor]),
                    start,
                    format!(
                        "the digits of a {spelled} literal are {allowed}; `{tail}` follows the number"
                    ),
                );
                return self.push(TokenKind::Int, start, Some(Literal::Int(0)));
            }
            if digits.is_empty() {
                self.diagnostic_with(
                    CODE_NUMBER_OUT_OF_RANGE,
                    format!("`{written}` holds no digits"),
                    start,
                    format!("a {spelled} literal names its base and its digits: `{sample}`"),
                );
                return self.push(TokenKind::Int, start, Some(Literal::Int(0)));
            }
            return match u128::from_str_radix(&digits, base) {
                Ok(value) => self.push(TokenKind::Int, start, Some(Literal::Int(value))),
                Err(_) => self.overflow(start, base),
            };
        }

        self.eat_digits(|c| c.is_ascii_digit());
        let mut is_float = false;
        // A digit run written flush against a `.` is a tuple member, not the
        // head of a float: `t.0.1` is two positions, while `0.75` and the
        // `0.5` in `x .0.5` (spaced off the dot) are what they spell.
        let after_member_dot = self
            .tokens
            .last()
            .is_some_and(|last| last.span.end() == self.base + start as u32)
            && matches!(
                self.tokens.last().map(|last| &last.kind),
                Some(TokenKind::Punct(Punct::Dot))
            );
        if !after_member_dot
            && self.peek() == Some(b'.')
            && matches!(self.peek_at(1), Some(b) if b.is_ascii_digit())
        {
            is_float = true;
            self.cursor += 1;
            self.eat_digits(|c| c.is_ascii_digit());
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            is_float = true;
            self.cursor += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.cursor += 1;
            }
            self.eat_digits(|c| c.is_ascii_digit());
        }

        if matches!(self.peek(), Some(byte) if byte.is_ascii_alphabetic() || byte == b'_') {
            let written = self.text[start..self.cursor].to_string();
            let stop = self.cursor;
            while matches!(self.peek(), Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_')
            {
                self.cursor += 1;
            }
            let tail = self.text[stop..self.cursor].to_string();
            self.diagnostic_with(
                CODE_NUMBER_OUT_OF_RANGE,
                format!("`{}` is not a number", &self.text[start..self.cursor]),
                start,
                format!(
                    "`{written}` is a number and `{tail}` is a name; a number ends where its digits end"
                ),
            );
            return if is_float {
                self.push(TokenKind::Float, start, Some(Literal::Float(0.0)))
            } else {
                self.push(TokenKind::Int, start, Some(Literal::Int(0)))
            };
        }
        let digits = Self::undigits(&self.text[start..self.cursor]);
        if is_float {
            match digits.parse::<f64>() {
                Ok(value) => self.push(TokenKind::Float, start, Some(Literal::Float(value))),
                Err(_) => self.diagnostic(
                    CODE_NUMBER_OUT_OF_RANGE,
                    format!("invalid float literal `{digits}`"),
                    start,
                ),
            }
        } else {
            match digits.parse::<u128>() {
                Ok(value) => self.push(TokenKind::Int, start, Some(Literal::Int(value))),
                Err(_) => self.overflow(start, 10),
            }
        }
    }

    fn overflow(&mut self, start: usize, radix: u32) {
        let text = &self.text[start..self.cursor];
        self.diagnostic(
            CODE_NUMBER_OUT_OF_RANGE,
            format!("integer literal `{text}` does not fit in 128 bits (base {radix})"),
            start,
        );
        self.push(TokenKind::Int, start, Some(Literal::Int(u128::MAX)));
    }

    fn eat_digits(&mut self, accept: impl Fn(u8) -> bool) {
        while matches!(self.peek(), Some(byte) if accept(byte) || byte == b'_') {
            self.cursor += 1;
        }
    }

    fn undigits(text: &str) -> String {
        text.chars().filter(|c| *c != '_').collect()
    }

    fn punct(&mut self, start: usize) {
        let (punct, width) = match self.longest_punct() {
            Some(found) => found,
            None => {
                let byte = self.peek().unwrap();
                self.diagnostic(
                    CODE_UNEXPECTED_CHAR,
                    format!("unexpected character `{}`", byte as char),
                    start,
                );
                self.cursor += 1;
                return;
            }
        };
        self.cursor += width;
        self.push(TokenKind::Punct(punct), start, None);
    }

    fn longest_punct(&self) -> Option<(Punct, usize)> {
        const THREE: [(&str, Punct); 3] = [
            ("..=", Punct::DotDotEq),
            ("<<=", Punct::ShlEq),
            (">>=", Punct::ShrEq),
        ];
        const TWO: [(&str, Punct); 22] = [
            ("..", Punct::DotDot),
            ("::", Punct::ColonColon),
            (":=", Punct::ColonEq),
            ("=>", Punct::FatArrow),
            ("->", Punct::Arrow),
            ("==", Punct::EqEq),
            ("!=", Punct::NotEq),
            ("<=", Punct::Le),
            (">=", Punct::Ge),
            ("<<", Punct::Shl),
            (">>", Punct::Shr),
            ("&&", Punct::AndAnd),
            ("||", Punct::OrOr),
            ("??", Punct::QuestionQuestion),
            ("+=", Punct::PlusEq),
            ("-=", Punct::MinusEq),
            ("*=", Punct::StarEq),
            ("/=", Punct::SlashEq),
            ("%=", Punct::PercentEq),
            ("|=", Punct::PipeEq),
            ("&=", Punct::AmpEq),
            ("^=", Punct::CaretEq),
        ];
        const SHORT: [(char, Punct); 20] = [
            (';', Punct::Semicolon),
            (',', Punct::Comma),
            (':', Punct::Colon),
            ('|', Punct::Pipe),
            ('&', Punct::Amp),
            ('^', Punct::Caret),
            ('~', Punct::Tilde),
            ('*', Punct::Star),
            ('+', Punct::Plus),
            ('-', Punct::Minus),
            ('/', Punct::Slash),
            ('%', Punct::Percent),
            ('!', Punct::Bang),
            ('<', Punct::Lt),
            ('>', Punct::Gt),
            ('=', Punct::Assign),
            ('(', Punct::LParen),
            (')', Punct::RParen),
            ('{', Punct::LBrace),
            ('?', Punct::Question),
        ];
        let three = self.slice(3);
        let two = self.slice(2);
        for (text, punct) in THREE {
            if three == text {
                return Some((punct, 3));
            }
        }
        for (text, punct) in TWO {
            if two == text {
                return Some((punct, 2));
            }
        }
        let head = self.peek()? as char;
        for (ch, punct) in SHORT {
            if head == ch {
                return Some((punct, 1));
            }
        }
        match head {
            '}' => Some((Punct::RBrace, 1)),
            '[' => Some((Punct::LBracket, 1)),
            ']' => Some((Punct::RBracket, 1)),
            '.' => Some((Punct::Dot, 1)),
            '#' => Some((Punct::Hash, 1)),
            _ => None,
        }
    }

    fn diagnostic_with(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        start: usize,
        help: impl Into<String>,
    ) {
        let span = Span::new(
            self.file,
            self.base + start as u32,
            (self.cursor - start) as u32,
        );
        self.diagnostics.push(
            Diagnostic::error(code, message)
                .with_span(span)
                .with_help(help),
        );
    }

    fn diagnostic(&mut self, code: &'static str, message: impl Into<String>, start: usize) {
        self.diagnostics
            .push(Diagnostic::error(code, message).with_span(Span::new(
                self.file,
                self.base + start as u32,
                (self.cursor - start) as u32,
            )));
    }

    fn next_utf8(&mut self) -> &'a str {
        let head = self.bytes[self.cursor];
        let width = if head < 0x80 {
            1
        } else if head >= 0xf0 {
            4
        } else if head >= 0xe0 {
            3
        } else {
            2
        };
        let end = (self.cursor + width).min(self.bytes.len());
        let slice = &self.text[self.cursor..end];
        self.cursor = end;
        slice
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.cursor).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.cursor + offset).copied()
    }

    fn at_end(&self) -> bool {
        self.cursor >= self.bytes.len()
    }

    fn slice(&self, width: usize) -> &'a str {
        let end = (self.cursor + width).min(self.bytes.len());
        &self.text[self.cursor..end]
    }

    fn push(&mut self, kind: TokenKind, start: usize, literal: Option<Literal>) {
        self.tokens.push(Token {
            kind,
            span: Span::new(
                self.file,
                self.base + start as u32,
                (self.cursor - start) as u32,
            ),
            literal,
            newline_before: std::mem::take(&mut self.newline_before),
        });
    }
}

impl Punct {
    pub fn compound_operator(self) -> Option<Punct> {
        self.assign_compound()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(text: &str) -> Vec<(bool, String)> {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", text);
        lex(&sources, file)
            .tokens
            .iter()
            .map(|t| (t.newline_before, t.kind.describe()))
            .collect()
    }

    fn flagged(pairs: &[(bool, &str)]) -> Vec<(bool, String)> {
        pairs
            .iter()
            .map(|(newline, kind)| (*newline, kind.to_string()))
            .collect()
    }

    fn kinds(text: &str) -> Vec<TokenKind> {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", text);
        lex(&sources, file).kinds()
    }

    fn diagnostics(text: &str) -> Vec<(String, String)> {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", text);
        lex(&sources, file)
            .diagnostics
            .into_iter()
            .map(|d| (d.code.to_string(), d.message))
            .collect()
    }

    #[test]
    fn lexes_hello_world() {
        assert_eq!(
            kinds("package main\nfn main() { println(\"hi\") }"),
            vec![
                TokenKind::Keyword(Keyword::Package),
                TokenKind::Ident,
                TokenKind::Keyword(Keyword::Fn),
                TokenKind::Ident,
                TokenKind::Punct(Punct::LParen),
                TokenKind::Punct(Punct::RParen),
                TokenKind::Punct(Punct::LBrace),
                TokenKind::Ident,
                TokenKind::Punct(Punct::LParen),
                TokenKind::Str,
                TokenKind::Punct(Punct::RParen),
                TokenKind::Punct(Punct::RBrace),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn keywords_beat_identifiers() {
        assert_eq!(
            kinds("fn if else while for in loop break continue defer match return as when"),
            vec![
                TokenKind::Keyword(Keyword::Fn),
                TokenKind::Keyword(Keyword::If),
                TokenKind::Keyword(Keyword::Else),
                TokenKind::Keyword(Keyword::While),
                TokenKind::Keyword(Keyword::For),
                TokenKind::Keyword(Keyword::In),
                TokenKind::Keyword(Keyword::Loop),
                TokenKind::Keyword(Keyword::Break),
                TokenKind::Keyword(Keyword::Continue),
                TokenKind::Keyword(Keyword::Defer),
                TokenKind::Keyword(Keyword::Match),
                TokenKind::Keyword(Keyword::Return),
                TokenKind::Keyword(Keyword::As),
                TokenKind::Keyword(Keyword::When),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn traits_self_and_dyn_are_reserved_words() {
        assert_eq!(
            kinds("trait Self dyn"),
            vec![
                TokenKind::Keyword(Keyword::Trait),
                TokenKind::Keyword(Keyword::SelfType),
                TokenKind::Keyword(Keyword::Dyn),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn declaration_punctuators_are_longest_match() {
        assert_eq!(
            kinds("a := b: T = c -> d => e ..= f .. g"),
            vec![
                TokenKind::Ident,
                TokenKind::Punct(Punct::ColonEq),
                TokenKind::Ident,
                TokenKind::Punct(Punct::Colon),
                TokenKind::Ident,
                TokenKind::Punct(Punct::Assign),
                TokenKind::Ident,
                TokenKind::Punct(Punct::Arrow),
                TokenKind::Ident,
                TokenKind::Punct(Punct::FatArrow),
                TokenKind::Ident,
                TokenKind::Punct(Punct::DotDotEq),
                TokenKind::Ident,
                TokenKind::Punct(Punct::DotDot),
                TokenKind::Ident,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn bitwise_punctuators_are_longest_match() {
        assert_eq!(
            kinds("a | b & c ^ d << e >> f ~g h |= i &= j ^= k <<= l >>= m"),
            vec![
                TokenKind::Ident,
                TokenKind::Punct(Punct::Pipe),
                TokenKind::Ident,
                TokenKind::Punct(Punct::Amp),
                TokenKind::Ident,
                TokenKind::Punct(Punct::Caret),
                TokenKind::Ident,
                TokenKind::Punct(Punct::Shl),
                TokenKind::Ident,
                TokenKind::Punct(Punct::Shr),
                TokenKind::Ident,
                TokenKind::Punct(Punct::Tilde),
                TokenKind::Ident,
                TokenKind::Ident,
                TokenKind::Punct(Punct::PipeEq),
                TokenKind::Ident,
                TokenKind::Punct(Punct::AmpEq),
                TokenKind::Ident,
                TokenKind::Punct(Punct::CaretEq),
                TokenKind::Ident,
                TokenKind::Punct(Punct::ShlEq),
                TokenKind::Ident,
                TokenKind::Punct(Punct::ShrEq),
                TokenKind::Ident,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn a_shift_beats_a_comparison_and_its_compound_form() {
        assert_eq!(
            kinds("a<<b a>>b a<=b a>=b a<<=b a>>=b a&&b a||b"),
            vec![
                TokenKind::Ident,
                TokenKind::Punct(Punct::Shl),
                TokenKind::Ident,
                TokenKind::Ident,
                TokenKind::Punct(Punct::Shr),
                TokenKind::Ident,
                TokenKind::Ident,
                TokenKind::Punct(Punct::Le),
                TokenKind::Ident,
                TokenKind::Ident,
                TokenKind::Punct(Punct::Ge),
                TokenKind::Ident,
                TokenKind::Ident,
                TokenKind::Punct(Punct::ShlEq),
                TokenKind::Ident,
                TokenKind::Ident,
                TokenKind::Punct(Punct::ShrEq),
                TokenKind::Ident,
                TokenKind::Ident,
                TokenKind::Punct(Punct::AndAnd),
                TokenKind::Ident,
                TokenKind::Ident,
                TokenKind::Punct(Punct::OrOr),
                TokenKind::Ident,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn string_prefixes_are_distinct_token_kinds() {
        assert_eq!(
            kinds("r\"raw\" c\"cstr\" $\"interp {x} {}\" \"plain\""),
            vec![
                TokenKind::RawStr,
                TokenKind::CString,
                TokenKind::InterpStr,
                TokenKind::Str,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn escapes_are_decoded_and_interpolation_is_kept_verbatim() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "\"a\\tb\\n\\\"c\\\"\"\n$\"x{}y{z}\"");
        let lexed = lex(&sources, file);
        assert_eq!(
            lexed.tokens[0].literal,
            Some(Literal::Text("a\tb\n\"c\"".to_string()))
        );
        assert_eq!(
            lexed.tokens[1].literal,
            Some(Literal::Text("x{}y{z}".to_string()))
        );
    }

    #[test]
    fn raw_strings_keep_backslashes() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "r\"C:\\dux\\std\"");
        assert_eq!(
            lex(&sources, file).tokens[0].literal,
            Some(Literal::Text("C:\\dux\\std".to_string()))
        );
    }

    #[test]
    fn numbers_cover_hex_underscores_and_floats() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "0xff_00 1_024 0.75 1e3");
        let lexed = lex(&sources, file);
        assert_eq!(lexed.tokens[0].literal, Some(Literal::Int(0xff00)));
        assert_eq!(lexed.tokens[1].literal, Some(Literal::Int(1024)));
        assert_eq!(lexed.tokens[2].literal, Some(Literal::Float(0.75)));
        assert_eq!(lexed.tokens[3].literal, Some(Literal::Float(1000.0)));
    }

    #[test]
    fn a_binary_literal_lands_the_number_it_spells() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "0b11011 0B1010_0101 0b0 0b1");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty());
        assert_eq!(lexed.tokens[0].literal, Some(Literal::Int(27)));
        assert_eq!(lexed.tokens[1].literal, Some(Literal::Int(165)));
        assert_eq!(lexed.tokens[2].literal, Some(Literal::Int(0)));
        assert_eq!(lexed.tokens[3].literal, Some(Literal::Int(1)));
    }

    #[test]
    fn a_digit_the_base_cannot_hold_is_said_where_it_is_written() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "0b102");
        let lexed = lex(&sources, file);
        assert_eq!(lexed.diagnostics[0].code, CODE_NUMBER_OUT_OF_RANGE);
        assert_eq!(
            lexed.diagnostics[0].message,
            "`0b102` is not a binary number"
        );
        assert_eq!(
            lexed.diagnostics[0].help.as_deref(),
            Some("the digits of a binary literal are `0` and `1`; `2` follows the number")
        );
    }

    #[test]
    fn a_binary_literal_wants_a_digit_not_a_name() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "0bxyz");
        let lexed = lex(&sources, file);
        assert_eq!(
            lexed.diagnostics[0].message,
            "`0bxyz` holds no binary digit"
        );
        assert_eq!(
            lexed.diagnostics[0].help.as_deref(),
            Some("the digits of a binary literal are `0` and `1`: `0b1011`")
        );
    }

    #[test]
    fn a_base_written_on_its_own_names_the_base_it_left_empty() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "0b 0x");
        let lexed = lex(&sources, file);
        assert_eq!(lexed.diagnostics[0].message, "`0b` holds no digits");
        assert_eq!(
            lexed.diagnostics[0].help.as_deref(),
            Some("a binary literal names its base and its digits: `0b1011`")
        );
        assert_eq!(lexed.diagnostics[1].message, "`0x` holds no digits");
        assert_eq!(
            lexed.diagnostics[1].help.as_deref(),
            Some("a hexadecimal literal names its base and its digits: `0xff`")
        );
    }

    #[test]
    fn a_binary_literal_too_wide_for_the_machine_is_said_in_its_base() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", format!("0b{}1", "1".repeat(128)));
        let lexed = lex(&sources, file);
        assert_eq!(lexed.diagnostics[0].code, CODE_NUMBER_OUT_OF_RANGE);
        assert!(
            lexed.diagnostics[0]
                .message
                .ends_with("does not fit in 128 bits (base 2)"),
            "{}",
            lexed.diagnostics[0].message
        );
    }

    #[test]
    fn a_text_between_marks_keeps_every_line_it_was_given() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "r#\"one\ntwo\tthree\"#");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty());
        assert_eq!(lexed.tokens[0].kind, TokenKind::RawStr);
        assert_eq!(
            lexed.tokens[0].literal,
            Some(Literal::Text("one\ntwo\tthree".to_string()))
        );
    }

    #[test]
    fn a_text_between_marks_reads_no_escapes() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "r#\"a\\nb\"#");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty());
        assert_eq!(
            lexed.tokens[0].literal,
            Some(Literal::Text("a\\nb".to_string()))
        );
    }

    #[test]
    fn a_quote_is_text_where_a_text_wears_marks() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "r#\"a \"b\" \"\"c\"#");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty());
        assert_eq!(
            lexed.tokens[0].literal,
            Some(Literal::Text("a \"b\" \"\"c".to_string()))
        );
    }

    #[test]
    fn the_marks_a_text_wears_say_what_closes_it() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "r##\"a \"# b\"##");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        assert_eq!(
            lexed.tokens[0].literal,
            Some(Literal::Text("a \"# b".to_string()))
        );
    }

    #[test]
    fn a_c_text_may_wear_marks_too() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "c#\"one\n\"two\"#");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty());
        assert_eq!(lexed.tokens[0].kind, TokenKind::CString);
        assert_eq!(
            lexed.tokens[0].literal,
            Some(Literal::Text("one\n\"two".to_string()))
        );
    }

    #[test]
    fn a_newline_inside_the_marks_is_text_not_the_end_of_a_statement() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "x := r#\"one\ntwo\"#\ny := 2");
        let lexed = lex(&sources, file);
        let assign = lexed
            .tokens
            .iter()
            .find(|token| token.kind == TokenKind::Punct(Punct::ColonEq))
            .expect("the assignment");
        assert!(!assign.newline_before);
        let at = lexed
            .tokens
            .iter()
            .position(|token| token.kind == TokenKind::RawStr)
            .expect("the text");
        assert!(
            !lexed.tokens[at].newline_before,
            "the text opens on the assign's line"
        );
        let second = &lexed.tokens[at + 1];
        assert_eq!(second.kind, TokenKind::Ident);
        assert!(
            second.newline_before,
            "the line the text closed on is the line it ended"
        );
    }

    #[test]
    fn an_unclosed_marked_text_names_the_marks_that_close_it() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "x := r##\"one\ntwo\n");
        let lexed = lex(&sources, file);
        assert_eq!(lexed.diagnostics[0].code, CODE_UNTERMINATED_STRING);
        assert_eq!(
            lexed.diagnostics[0].message,
            "a raw string is missing its closing `\"##`"
        );
        assert_eq!(
            lexed.diagnostics[0].help.as_deref(),
            Some("the text is written between `r##\"` and `\"##`")
        );
    }

    #[test]
    fn three_quotes_are_answered_with_the_marks_that_replace_them() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "x := \"\"\"one \"two\"\ntwo\"\"\"\ny := 2");
        let lexed = lex(&sources, file);
        assert_eq!(
            lexed
                .diagnostics
                .iter()
                .map(|one| one.message.clone())
                .collect::<Vec<_>>(),
            vec!["`\"\"\"` is not how a text is written"]
        );
        assert_eq!(
            lexed.diagnostics[0].help.as_deref(),
            Some("a text that runs over lines, or holds a quote, is written r#\"…\"#")
        );
        let at = lexed
            .tokens
            .iter()
            .position(|token| token.kind == TokenKind::RawStr)
            .expect("the text the program meant");
        assert_eq!(
            lexed.tokens[at].literal,
            Some(Literal::Text("one \"two\"\ntwo".to_string()))
        );
        assert!(lexed.tokens.iter().any(|token| token.text(&sources) == "y"));
    }

    #[test]
    fn holes_survive_a_text_written_between_marks() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "$#\"a {n} b\"#");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty());
        assert_eq!(lexed.tokens[0].kind, TokenKind::InterpStr);
        assert_eq!(
            lexed.tokens[0].literal,
            Some(Literal::Text("a {n} b".to_string()))
        );
    }

    #[test]
    fn a_hole_holds_a_quote_where_the_text_wears_marks() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "$#\"{f(\"in\")}\"# y := 2");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        assert_eq!(lexed.tokens[0].kind, TokenKind::InterpStr);
        assert_eq!(lexed.tokens[1].kind, TokenKind::Ident);
    }

    #[test]
    fn an_interpolated_text_reads_the_escapes_a_plain_one_reads() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "$\"a\\nb\\rc\"");
        let lexed = lex(&sources, file);
        assert!(lexed.diagnostics.is_empty());
        assert_eq!(
            lexed.tokens[0].literal,
            Some(Literal::Text("a\nb\rc".to_string()))
        );
    }

    #[test]
    fn an_escape_the_interpolated_text_does_not_know_is_said_once() {
        let codes: Vec<String> = diagnostics("$\"a\\qb\"")
            .into_iter()
            .map(|(code, _)| code)
            .collect();
        assert_eq!(codes, vec![CODE_BAD_ESCAPE.to_string()]);
    }

    #[test]
    fn a_brace_after_a_backslash_is_answered_with_the_brace_doubled() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "$\"a\\{b}\"");
        let lexed = lex(&sources, file);
        assert_eq!(lexed.diagnostics[0].code, CODE_BAD_ESCAPE);
        assert_eq!(
            lexed.diagnostics[0].message,
            "`\\{` is not how a brace is written"
        );
        assert_eq!(
            lexed.diagnostics[0].help.as_deref(),
            Some("a brace that stands for itself is doubled: `{{`")
        );
    }

    #[test]
    fn three_quotes_at_the_end_of_a_hole_do_not_open_a_text() {
        let codes: Vec<String> = diagnostics("$#\"a {n}")
            .into_iter()
            .map(|(code, _)| code)
            .collect();
        assert_eq!(codes, vec![CODE_UNTERMINATED_STRING.to_string()]);
    }

    #[test]
    fn a_digit_run_after_a_dot_is_a_member_not_a_float() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "t.0.1");
        let lexed = lex(&sources, file);
        let kinds: Vec<_> = lexed.tokens.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Ident,
                TokenKind::Punct(Punct::Dot),
                TokenKind::Int,
                TokenKind::Punct(Punct::Dot),
                TokenKind::Int,
                TokenKind::Eof,
            ],
            "`t.0.1` walks two positions, it does not read a float"
        );
    }

    #[test]
    fn unterminated_string_recovers_at_next_line() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "x := \"oops\ny := 1");
        let lexed = lex(&sources, file);
        assert!(matches!(
            lexed.diagnostics.first().map(|d| d.code),
            Some(CODE_UNTERMINATED_STRING)
        ));
        assert_eq!(
            lexed.kinds().last(),
            Some(&TokenKind::Eof),
            "lexer must always terminate with Eof"
        );
        assert!(lexed
            .tokens
            .iter()
            .any(|t| t.kind == TokenKind::Ident && t.text(&sources) == "y"));
    }

    #[test]
    fn reports_bad_escape_and_unexpected_character() {
        let codes: Vec<String> = diagnostics("\"\\q\"").into_iter().map(|(c, _)| c).collect();
        assert_eq!(codes, vec![CODE_BAD_ESCAPE.to_string()]);
        let (code, message) = diagnostics("@").remove(0);
        assert_eq!(code, CODE_UNEXPECTED_CHAR);
        assert!(message.contains('@'), "{message}");
    }

    #[test]
    fn character_literals_are_runes() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "'0' 'é'");
        let lexed = lex(&sources, file);
        assert_eq!(lexed.tokens[0].literal, Some(Literal::Char('0')));
        assert_eq!(lexed.tokens[1].literal, Some(Literal::Char('é')));
    }

    #[test]
    fn lexing_a_range_keeps_spans_absolute() {
        let text = "println(\"a{x + 1}\")";
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", text);
        let inner = lex_range(&sources, file, 11, 16);
        let kinds: Vec<(String, u32, u32)> = inner
            .tokens
            .iter()
            .map(|t| (t.kind.describe(), t.span.start, t.span.len))
            .collect();
        let expected: Vec<(String, u32, u32)> = [
            ("identifier", 11, 1),
            ("`+`", 13, 1),
            ("integer literal", 15, 1),
            ("end of input", 16, 0),
        ]
        .into_iter()
        .map(|(kind, start, len)| (kind.to_string(), start, len))
        .collect();
        assert_eq!(kinds, expected);
        assert_eq!(inner.tokens[0].text(&sources), "x");
    }

    #[test]
    fn a_newline_is_recorded_on_the_token_that_follows_it() {
        assert_eq!(
            flags("a\nb b\n\nc"),
            flagged(&[
                (false, "identifier"),
                (true, "identifier"),
                (false, "identifier"),
                (true, "identifier"),
                (false, "end of input"),
            ])
        );
    }

    #[test]
    fn a_newline_inside_a_raw_string_does_not_start_a_new_line() {
        assert_eq!(
            flags("r\"a\nb\"\nc"),
            flagged(&[
                (false, "raw string literal"),
                (true, "identifier"),
                (false, "end of input"),
            ])
        );
    }

    #[test]
    fn comments_are_trivia() {
        assert_eq!(
            kinds("// leading\nx // trailing\n"),
            vec![TokenKind::Ident, TokenKind::Eof]
        );
    }

    #[test]
    fn a_comment_keeps_its_text_and_its_place() {
        let written = "// leading\nx // trailing\n";
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", written);
        let lexed = lex(&sources, file);
        assert_eq!(
            lexed
                .comments
                .iter()
                .map(|c| (c.span.start as usize, c.text.as_str()))
                .collect::<Vec<(usize, &str)>>(),
            vec![
                (0, "// leading"),
                (written.find("// trailing").unwrap(), "// trailing")
            ]
        );
        assert_eq!(lexed.comments[1].text(&sources), "// trailing");
    }

    #[test]
    fn a_slash_inside_a_string_is_not_a_comment() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "x := \"// not a comment\" // but this is\n");
        let lexed = lex(&sources, file);
        assert_eq!(lexed.comments.len(), 1);
        assert_eq!(lexed.comments[0].text, "// but this is");
    }

    #[test]
    fn a_block_comment_is_trivia_too() {
        assert_eq!(
            kinds("/* hidden */ x /* also hidden */\n"),
            vec![TokenKind::Ident, TokenKind::Eof]
        );
    }

    #[test]
    fn a_block_comment_keeps_every_line_it_was_given() {
        let written = "/* one\n   two */\nx\n";
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", written);
        let lexed = lex(&sources, file);
        assert_eq!(lexed.comments.len(), 1);
        assert_eq!(lexed.comments[0].text, "/* one\n   two */");
        assert_eq!(lexed.comments[0].text(&sources), "/* one\n   two */");
        assert!(lexed.comments[0].is_block());
    }

    #[test]
    fn a_block_comment_holds_another_one() {
        assert_eq!(
            kinds("/* one /* and two */ still the same */ x\n"),
            vec![TokenKind::Ident, TokenKind::Eof]
        );
    }

    #[test]
    fn a_block_comment_ends_where_its_star_slash_says() {
        assert_eq!(
            kinds("/* a */ /* b */ x /* c */ y\n"),
            vec![TokenKind::Ident, TokenKind::Ident, TokenKind::Eof]
        );
    }

    #[test]
    fn a_line_comment_hides_a_star_slash_it_never_opened() {
        assert_eq!(
            kinds("// /* not a block\nx\n"),
            vec![TokenKind::Ident, TokenKind::Eof]
        );
    }

    #[test]
    fn a_slash_star_inside_a_string_is_not_a_comment() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "x := \"/* in a string */\"\n");
        let lexed = lex(&sources, file);
        assert!(lexed.comments.is_empty());
        assert_eq!(
            lexed.tokens.iter().map(|t| t.kind).collect::<Vec<_>>(),
            vec![
                TokenKind::Ident,
                TokenKind::Punct(Punct::ColonEq),
                TokenKind::Str,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn a_line_broken_inside_a_block_comment_ends_the_statement() {
        let kinds = |text: &str| {
            let mut sources = SourceMap::new();
            let file = sources.add("t.dux", text);
            lex(&sources, file)
                .tokens
                .iter()
                .map(|t| (t.kind, t.newline_before))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds("x := 1 /* one\ntwo */ y\n"),
            vec![
                (TokenKind::Ident, false),
                (TokenKind::Punct(Punct::ColonEq), false),
                (TokenKind::Int, false),
                (TokenKind::Ident, true),
                (TokenKind::Eof, true),
            ]
        );
        assert_eq!(
            kinds("x := 1 /* one */ y\n"),
            vec![
                (TokenKind::Ident, false),
                (TokenKind::Punct(Punct::ColonEq), false),
                (TokenKind::Int, false),
                (TokenKind::Ident, false),
                (TokenKind::Eof, true),
            ]
        );
    }

    #[test]
    fn a_block_comment_that_never_closes_is_said_out_loud() {
        let mut sources = SourceMap::new();
        let file = sources.add("t.dux", "x := 1 /* and on, and on\n");
        let lexed = lex(&sources, file);
        assert_eq!(lexed.diagnostics.len(), 1);
        assert_eq!(lexed.diagnostics[0].code, CODE_UNTERMINATED_COMMENT);
        assert_eq!(
            lexed.diagnostics[0].message,
            "a `/* */` comment is missing its closing `*/`"
        );
        assert_eq!(
            kinds("x := 1 /* never closed\ny := 2\n"),
            vec![
                TokenKind::Ident,
                TokenKind::Punct(Punct::ColonEq),
                TokenKind::Int,
                TokenKind::Eof
            ]
        );
    }
}
