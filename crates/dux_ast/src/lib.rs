pub mod closures;
pub mod dump;
pub mod fmt;
pub mod imports;
pub mod qualifiers;
pub mod sugar;

pub use imports::{own_word, Imports};

use dux_source::Span;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

impl Ident {
    pub fn new(name: impl Into<String>, span: Span) -> Self {
        Self {
            name: name.into(),
            span,
        }
    }
}

/// One piece of a `$".."` literal.
#[derive(Clone, Debug, PartialEq)]
pub enum InterpolationPart {
    Text(String),
    Hole { written: Option<Expr>, span: Span },
}

/// How a text is written. The number beside a raw spelling is the count of `#`
/// written between the prefix and the quotes: `r".."` wears none, `r#".."#`
/// wears one, and the count says what closes the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrKind {
    Utf8,
    Raw(u32),
    CString(u32),
}

impl Type {
    /// The type written out: what a reader would put between backticks in a
    /// diagnostic, and what an impl's spelled owner is built from.
    pub fn spelled(&self) -> String {
        match self {
            Type::Named { name, args, .. } => {
                if args.is_empty() {
                    name.clone()
                } else {
                    format!(
                        "{name}<{}>",
                        args.iter()
                            .map(Type::spelled)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            Type::Pointer { pointee, .. } => format!("*{}", pointee.spelled()),
            Type::Slice { element, .. } => format!("[{}]", element.spelled()),
            Type::Tuple { elements, .. } => format!(
                "({})",
                elements
                    .iter()
                    .map(Type::spelled)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Type::Function {
                params, return_ty, ..
            } => format!(
                "fn({}){}",
                params
                    .iter()
                    .map(Type::spelled)
                    .collect::<Vec<_>>()
                    .join(", "),
                return_ty
                    .as_ref()
                    .map(|t| format!(" -> {}", t.spelled()))
                    .unwrap_or_default()
            ),
            _ => "<written>".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    Named {
        name: String,
        args: Vec<Type>,
        span: Span,
    },
    Pointer {
        pointee: Box<Type>,
        span: Span,
    },
    Slice {
        element: Box<Type>,
        span: Span,
    },
    Array {
        element: Box<Type>,
        len: Box<Expr>,
        span: Span,
    },
    Tuple {
        elements: Vec<Type>,
        span: Span,
    },
    Function {
        params: Vec<Type>,
        return_ty: Option<Box<Type>>,
        span: Span,
    },
    /// A value passed where a type is expected, as in `zeros<4>()` for a
    /// `const N: usize` parameter.
    ConstArgument {
        value: Box<Expr>,
        span: Span,
    },
    /// A parameter written `impl Show + Ord`: the caller picks the type, and
    /// all the function is told is what it must stand behind. Only a
    /// parameter may be written this way.
    ImplTrait {
        bounds: Vec<Ident>,
        span: Span,
    },
    /// A parameter of a `fn` written where a value goes, and the type the
    /// place it lands in answers for it. Only a closure's parameter is
    /// written this way: the slot the `fn` stands in says what it holds.
    Infer {
        span: Span,
    },
    Error {
        span: Span,
    },
}

impl Type {
    pub fn span(&self) -> Span {
        match self {
            Type::Named { span, .. }
            | Type::Pointer { span, .. }
            | Type::Slice { span, .. }
            | Type::Array { span, .. }
            | Type::Tuple { span, .. }
            | Type::Function { span, .. }
            | Type::ConstArgument { span, .. }
            | Type::ImplTrait { span, .. }
            | Type::Infer { span }
            | Type::Error { span } => *span,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Set,
    Add,
    Sub,
    Div,
    Mul,
    Mod,
    BitOr,
    BitAnd,
    BitXor,
    Shl,
    Shr,
}

impl AssignOp {
    pub fn symbol(self) -> &'static str {
        match self {
            AssignOp::Set => "=",
            AssignOp::Add => "+=",
            AssignOp::Sub => "-=",
            AssignOp::Mul => "*=",
            AssignOp::Div => "/=",
            AssignOp::Mod => "%=",
            AssignOp::BitOr => "|=",
            AssignOp::BitAnd => "&=",
            AssignOp::BitXor => "^=",
            AssignOp::Shl => "<<=",
            AssignOp::Shr => ">>=",
        }
    }

    /// The compound forms of `&`, `|`, `^`, `<<` and `>>`.
    pub fn is_bitwise(self) -> bool {
        matches!(
            self,
            AssignOp::BitOr | AssignOp::BitAnd | AssignOp::BitXor | AssignOp::Shl | AssignOp::Shr
        )
    }

    /// `<<=` and `>>=` read their right-hand side as a count, not as a value
    /// of the type being stepped.
    pub fn is_shift(self) -> bool {
        matches!(self, AssignOp::Shl | AssignOp::Shr)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
    AddressOf,
    Load,
}

impl UnaryOp {
    pub fn symbol(self) -> &'static str {
        match self {
            UnaryOp::Neg => "-",
            UnaryOp::Not => "!",
            UnaryOp::BitNot => "~",
            UnaryOp::AddressOf => "&",
            UnaryOp::Load => "*",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitOr,
    BitAnd,
    BitXor,
    Shl,
    Shr,
    Eq,
    NotEq,
    Lt,
    Gt,
    Le,
    Ge,
    And,
    Or,
}

impl BinaryOp {
    /// The ladder a game reads: `&&` and `||` join conditions below the
    /// comparisons, the bitwise operators join bits above them — so
    /// `flags & MASK != 0` means what it says, the way Rust orders it and not
    /// the way C does — a shift steps, and arithmetic binds tightest.
    pub fn precedence(self) -> u8 {
        match self {
            BinaryOp::Or => 1,
            BinaryOp::And => 2,
            BinaryOp::Eq | BinaryOp::NotEq => 3,
            BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Ge => 4,
            BinaryOp::BitOr => 5,
            BinaryOp::BitXor => 6,
            BinaryOp::BitAnd => 7,
            BinaryOp::Shl | BinaryOp::Shr => 8,
            BinaryOp::Add | BinaryOp::Sub => 9,
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => 10,
        }
    }

    /// `&`, `|`, `^`, `<<` and `>>`: they need whole numbers, not text, not
    /// pointers, not `bool`s (which have `&&` and `||` for joining).
    pub fn is_bitwise(self) -> bool {
        matches!(
            self,
            BinaryOp::BitOr | BinaryOp::BitAnd | BinaryOp::BitXor | BinaryOp::Shl | BinaryOp::Shr
        )
    }

    /// A shift keeps the type it was handed and reads the other side only as
    /// a count, so it does not meet the two operands in a common type.
    pub fn is_shift(self) -> bool {
        matches!(self, BinaryOp::Shl | BinaryOp::Shr)
    }

    pub fn is_comparison(self) -> bool {
        matches!(
            self,
            BinaryOp::Eq
                | BinaryOp::NotEq
                | BinaryOp::Lt
                | BinaryOp::Gt
                | BinaryOp::Le
                | BinaryOp::Ge
        )
    }

    pub fn symbol(self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Mod => "%",
            BinaryOp::BitOr => "|",
            BinaryOp::BitAnd => "&",
            BinaryOp::BitXor => "^",
            BinaryOp::Shl => "<<",
            BinaryOp::Shr => ">>",
            BinaryOp::Eq => "==",
            BinaryOp::NotEq => "!=",
            BinaryOp::Lt => "<",
            BinaryOp::Gt => ">",
            BinaryOp::Le => "<=",
            BinaryOp::Ge => ">=",
            BinaryOp::And => "&&",
            BinaryOp::Or => "||",
        }
    }
}

/// A pattern: what a `match` arm or a pattern condition asks for. A bare
/// name is [`Pattern::Name`], because `None` and `pixels` look identical until
/// the checker knows whether the name names a variant.
#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    Wildcard {
        span: Span,
    },
    /// The `else =>` tail, which matches whatever is left.
    Else {
        span: Span,
    },
    Name {
        name: Ident,
        span: Span,
    },
    Literal {
        value: Box<Expr>,
        span: Span,
    },
    Path {
        qualifier: String,
        name: String,
        span: Span,
    },
    Tuple {
        qualifier: Option<String>,
        name: String,
        elements: Vec<Pattern>,
        span: Span,
    },
    Struct {
        qualifier: Option<String>,
        name: String,
        fields: Vec<FieldPattern>,
        rest: bool,
        span: Span,
    },
    Range {
        start: Box<Pattern>,
        end: Box<Pattern>,
        inclusive: bool,
        span: Span,
    },
    Or {
        alternatives: Vec<Pattern>,
        span: Span,
    },
    Error {
        span: Span,
    },
}

impl Pattern {
    pub fn span(&self) -> Span {
        match self {
            Pattern::Wildcard { span }
            | Pattern::Else { span }
            | Pattern::Name { span, .. }
            | Pattern::Literal { span, .. }
            | Pattern::Path { span, .. }
            | Pattern::Tuple { span, .. }
            | Pattern::Struct { span, .. }
            | Pattern::Range { span, .. }
            | Pattern::Or { span, .. }
            | Pattern::Error { span } => *span,
        }
    }

    /// The names the pattern binds, in the order they are written.
    pub fn binders(&self) -> Vec<Ident> {
        match self {
            Pattern::Name { name, .. } => vec![name.clone()],
            Pattern::Tuple { elements, .. } => elements.iter().flat_map(Self::binders).collect(),
            Pattern::Struct { fields, .. } => {
                fields.iter().flat_map(FieldPattern::binders).collect()
            }
            Pattern::Or { alternatives, .. } => {
                let mut names = Vec::new();
                for alternative in alternatives {
                    for binder in alternative.binders() {
                        if !names.iter().any(|known: &Ident| known.name == binder.name) {
                            names.push(binder);
                        }
                    }
                }
                names
            }
            Pattern::Range { start, end, .. } => {
                let mut binders = start.binders();
                binders.extend(end.binders());
                binders
            }
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldPattern {
    /// `{ w, h }`: the field is bound to a name of its own.
    Shorthand { name: Ident, span: Span },
    /// `{ w: Pattern::Literal(..) }`: the field is matched against a pattern.
    Nested {
        name: Ident,
        pattern: Box<Pattern>,
        span: Span,
    },
}

impl FieldPattern {
    pub fn span(&self) -> Span {
        match self {
            FieldPattern::Shorthand { span, .. } | FieldPattern::Nested { span, .. } => *span,
        }
    }

    pub fn binders(&self) -> Vec<Ident> {
        match self {
            FieldPattern::Shorthand { name, .. } => vec![name.clone()],
            FieldPattern::Nested { pattern, .. } => pattern.binders(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MatchBody {
    Expr(Expr),
    Block(Block),
    /// `=> return e`, `=> break`: an arm may run a statement, which is how
    /// propagation is written while `?` is still on the shelf.
    Stmt(Stmt),
}

impl MatchBody {
    pub fn span(&self) -> Span {
        match self {
            MatchBody::Expr(expr) => expr.span(),
            MatchBody::Block(block) => block.span,
            MatchBody::Stmt(stmt) => stmt.span(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: MatchBody,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int {
        value: u128,
        span: Span,
    },
    Float {
        value: f64,
        span: Span,
    },
    Str {
        text: String,
        kind: StrKind,
        span: Span,
    },
    Char {
        value: char,
        span: Span,
    },
    Bool {
        value: bool,
        span: Span,
    },
    Ident {
        name: String,
        span: Span,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
        span: Span,
    },
    Field {
        base: Box<Expr>,
        name: Ident,
        span: Span,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    Range {
        start: Option<Box<Expr>>,
        end: Option<Box<Expr>>,
        inclusive: bool,
        span: Span,
    },
    Member {
        base: Box<Expr>,
        index: u32,
        span: Span,
    },
    Tuple {
        elements: Vec<Expr>,
        span: Span,
    },
    ArrayLiteral {
        elements: Vec<Expr>,
        span: Span,
    },
    RepeatedArray {
        value: Box<Expr>,
        len: Box<Expr>,
        span: Span,
    },
    /// A name, possibly qualified (`Shape::Rect`), possibly with the type
    /// arguments written out (`max<i64>`, `HashMap<string, i32>`). An empty
    /// qualifier means the name stands alone.
    Path {
        qualifier: String,
        name: String,
        args: Vec<Type>,
        span: Span,
    },
    StructLiteral {
        name: String,
        args: Vec<Type>,
        fields: Vec<(Ident, Expr)>,
        span: Span,
    },
    /// The condition of `if P := e` / `for P := e`: a pattern matched against
    /// a value, binding on success.
    CondBinding {
        pattern: Pattern,
        value: Box<Expr>,
        span: Span,
    },
    Match {
        subject: Box<Expr>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    /// A `$".."` literal broken into literal text and holes. A hole with no
    /// written expression (`{}`) takes its value from the trailing arguments of
    /// the call it is passed to, in order (README rule 10).
    InterpString {
        parts: Vec<InterpolationPart>,
        /// The `#` written between the `$` and the quotes. One that wears none
        /// ends at the first quote on its line; one written between marks runs
        /// over lines and may hold a quote inside a hole.
        marks: u32,
        span: Span,
    },
    /// An argument written with the name of the parameter it stands for
    /// (`pow(base=5, exponent=2)`). The name is matched where the callee's
    /// parameters are known; everywhere else this is the value it carries.
    NamedArg {
        name: Ident,
        value: Box<Expr>,
        span: Span,
    },
    If {
        cond: Box<Expr>,
        then_arm: Box<Expr>,
        else_arm: Option<Box<Expr>>,
        span: Span,
    },
    /// A block used where a value is expected; its value is the block's last
    /// expression statement.
    Block {
        block: Block,
        value: Box<Expr>,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
        span: Span,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        span: Span,
    },
    Cast {
        value: Box<Expr>,
        target: Type,
        span: Span,
    },
    /// `x?`: a `Result` or `Option` unwrapped where it stands, the failure
    /// case handed back by the enclosing function.
    Try {
        operand: Box<Expr>,
        span: Span,
    },
    /// `a.?b.c`: the rest of a chain written through an `Option`. When what
    /// stands before `.?` holds nothing the chain holds nothing, and the rest
    /// is never reached; when it holds a value, the rest is written on that
    /// value. The answer is an `Option` either way, so a chain that ends in an
    /// `Option` answers with that one rather than a box around it.
    Chain {
        source: Box<Expr>,
        rest: Box<Expr>,
        span: Span,
    },
    /// Where the value an `Option` may hold stands in the rest of a chain:
    /// written by `.?`, never written by hand.
    Held {
        span: Span,
    },
    /// `a ?? b`: what `a` holds, or what was written to stand in when it holds
    /// nothing. The stand-in is read only when there is nothing to take, so it
    /// may do the work a plain argument would have done for nothing.
    Coalesce {
        held: Box<Expr>,
        otherwise: Box<Expr>,
        span: Span,
    },
    /// A type written where a value goes, and only `make` and `makes` read
    /// it: `makes(Option<rawptr>, 4)` names a type, and the parser says so.
    TypeLit {
        ty: Type,
        span: Span,
    },
    /// A `fn` written where a value goes: the same shape as a declaration,
    /// without a name. `Program::lift_closures` settles where it lives.
    FnLit {
        params: Vec<Param>,
        return_ty: Option<Type>,
        body: Block,
        span: Span,
    },
    Paren {
        inner: Box<Expr>,
        span: Span,
    },
    Error {
        span: Span,
    },
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Int { span, .. }
            | Expr::Float { span, .. }
            | Expr::Str { span, .. }
            | Expr::Char { span, .. }
            | Expr::Bool { span, .. }
            | Expr::Ident { span, .. }
            | Expr::Call { span, .. }
            | Expr::Field { span, .. }
            | Expr::Index { span, .. }
            | Expr::Range { span, .. }
            | Expr::Member { span, .. }
            | Expr::Tuple { span, .. }
            | Expr::ArrayLiteral { span, .. }
            | Expr::RepeatedArray { span, .. }
            | Expr::Path { span, .. }
            | Expr::StructLiteral { span, .. }
            | Expr::InterpString { span, .. }
            | Expr::NamedArg { span, .. }
            | Expr::CondBinding { span, .. }
            | Expr::Match { span, .. }
            | Expr::If { span, .. }
            | Expr::Block { span, .. }
            | Expr::FnLit { span, .. }
            | Expr::Unary { span, .. }
            | Expr::Binary { span, .. }
            | Expr::Cast { span, .. }
            | Expr::Try { span, .. }
            | Expr::Chain { span, .. }
            | Expr::Held { span, .. }
            | Expr::Coalesce { span, .. }
            | Expr::TypeLit { span, .. }
            | Expr::Paren { span, .. }
            | Expr::Error { span } => *span,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Binding {
        name: Ident,
        ty: Option<Type>,
        value: Option<Expr>,
        span: Span,
    },
    Assign {
        target: Expr,
        op: AssignOp,
        value: Expr,
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Break {
        span: Span,
    },
    Continue {
        span: Span,
    },
    Defer {
        stmt: Box<Stmt>,
        span: Span,
    },
    Block {
        block: Block,
        span: Span,
    },
    If {
        cond: Expr,
        then_branch: Block,
        else_branch: Option<Box<Stmt>>,
        span: Span,
    },
    Loop {
        body: Block,
        span: Span,
    },
    For {
        kind: ForKind,
        body: Block,
        span: Span,
    },
    Match {
        subject: Expr,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Error {
        span: Span,
    },
}

/// `for` has four shapes that share a body: a condition (`for full(bag) { }`,
/// the loop `while` used to spell), the C-style three clause form (comma
/// separated, `fizzbuzz.dux`), iteration over values or index+value, and a bare
/// `for { }` which lowers to `Stmt::Loop`.
#[derive(Clone, Debug, PartialEq)]
pub enum ForKind {
    /// The loop a `bool` runs: the body runs for as long as the condition holds.
    Condition { cond: Expr },
    ThreeClause {
        init: Box<Stmt>,
        cond: Expr,
        step: Box<Stmt>,
    },
    In {
        index: Option<Ident>,
        value: Ident,
        iterable: Expr,
    },
}

impl Stmt {
    pub fn span(&self) -> Span {
        match self {
            Stmt::Binding { span, .. }
            | Stmt::Assign { span, .. }
            | Stmt::Expr { span, .. }
            | Stmt::Return { span, .. }
            | Stmt::Break { span }
            | Stmt::Continue { span }
            | Stmt::Defer { span, .. }
            | Stmt::Block { span, .. }
            | Stmt::If { span, .. }
            | Stmt::Loop { span, .. }
            | Stmt::For { span, .. }
            | Stmt::Match { span, .. }
            | Stmt::Error { span } => *span,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: Ident,
    pub ty: Type,
    /// What the parameter stands for when the call leaves its argument out:
    /// `fn log(message: string, level: Level = Level::Info)`. Only the last
    /// parameters are written this way, and only they may be left out.
    pub default: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FnDecl {
    pub attributes: Vec<Attribute>,
    /// What `pub` says about this declaration: whether a name written in
    /// another module may reach it.
    pub private: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub return_ty: Option<Type>,
    pub body: Block,
    /// Whether the declaration wrote a body at all. An `extern` block declares
    /// a function whose body lives in another library and a trait's bare method
    /// asks for one, so neither has a body to read; a body written `{ }` is
    /// there and does nothing.
    pub has_body: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    /// The whole name of the package, dots and all: `std.strings`. It is a
    /// name, never a path — no directory answers it.
    pub package: String,
    /// The name `as` wrote for it, when the file would rather say it shorter
    /// or under something of its own.
    pub alias: Option<Ident>,
    pub span: Span,
}

impl Import {
    /// The name the import binds: what the file writes before a dot.
    pub fn binding(&self) -> &str {
        self.alias
            .as_ref()
            .map(|alias| alias.name.as_str())
            .unwrap_or_else(|| {
                self.package
                    .rsplit('.')
                    .next()
                    .unwrap_or(self.package.as_str())
            })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    pub name: String,
    pub arguments: Vec<AttributeArgument>,
    pub span: Span,
}

impl Attribute {
    pub fn string_argument(&self) -> Option<&str> {
        self.arguments.first().and_then(|a| match a {
            AttributeArgument::Literal(text) => Some(text.as_str()),
            AttributeArgument::Named(_, _) => None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttributeArgument {
    Literal(String),
    Named(String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeParam {
    pub name: Ident,
    pub is_const: bool,
    pub ty: Option<Type>,
    /// The traits a parameter is asked to stand behind: `T: Show + Ord`.
    pub bounds: Vec<Ident>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: Ident,
    pub ty: Type,
    /// What the field stands for when a record value leaves it out. A field
    /// written without one must be written at every value of the record.
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructDecl {
    pub attributes: Vec<Attribute>,
    pub private: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParam>,
    pub fields: Vec<Field>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: Ident,
    pub body: VariantBody,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum VariantBody {
    Empty,
    Tuple(Vec<Type>),
    Named(Vec<Field>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumDecl {
    pub attributes: Vec<Attribute>,
    pub private: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParam>,
    pub variants: Vec<Variant>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConstDecl {
    pub attributes: Vec<Attribute>,
    pub private: bool,
    pub name: Ident,
    pub ty: Option<Type>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlobalDecl {
    pub attributes: Vec<Attribute>,
    pub private: bool,
    pub name: Ident,
    pub ty: Option<Type>,
    pub value: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeAliasDecl {
    pub private: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParam>,
    pub aliased: Type,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImplDecl {
    pub private: bool,
    /// The trait the block implements, when it implements one: `Ord` in
    /// `impl Ord for Point`. An impl without one extends the type itself.
    pub trait_name: Option<Ident>,
    /// What was written after the trait: `i32` in `impl Iterator<i32> for Iter`.
    pub trait_args: Vec<Type>,
    pub type_name: Ident,
    /// The parameters of the type being extended: `impl Pair<A, B>`. A method
    /// of such an impl is code that means something once a record says what
    /// `A` and `B` are.
    pub type_params: Vec<TypeParam>,
    /// The type being extended, said with concrete arguments:
    /// `impl From<VkError, Error>`. A method of such an impl belongs to that
    /// one pairing — which is how `?` finds a written step from one error
    /// type to another.
    pub type_args: Vec<Type>,
    pub methods: Vec<FnDecl>,
    pub span: Span,
}

impl ImplDecl {
    /// Whether this block implements a trait rather than extending a type.
    pub fn is_trait_impl(&self) -> bool {
        self.trait_name.is_some()
    }

    /// The owner a method belongs to. Usually that is the impl's name. A
    /// `From` impl's method belongs to one pairing of error types, and the
    /// pairing is written in the method's own signature: `fn from(r:
    /// VkError) -> Error` is `From<VkError, Error>`, which is what `?` looks
    /// up when the error it carries is not the one the function returns.
    pub fn owner_of(&self, method: &FnDecl) -> String {
        if !self.is_trait_impl()
            && Self::says_from(&self.type_name.name)
            && self.type_params.is_empty()
            && method.params.len() == 1
            && method.type_params.is_empty()
        {
            if let Some(returned) = &method.return_ty {
                return format!(
                    "{}<{}, {}>",
                    self.type_name.name,
                    method.params[0].ty.spelled(),
                    returned.spelled()
                );
            }
        }
        self.type_name.name.clone()
    }

    /// Whether this impl pairs one error type with another: the step `?`
    /// takes when the failure it holds is not the failure its function
    /// hands back.
    pub fn is_conversion(&self, method: &FnDecl) -> bool {
        !self.is_trait_impl()
            && Self::says_from(&self.type_name.name)
            && self.owner_of(method) != self.type_name.name
    }

    /// Whether a name is `From`, or one module's `From`. `Transform` ends
    /// these letters too, and is not the same word.
    fn says_from(name: &str) -> bool {
        name == "From" || name.ends_with(".From") || name.ends_with("::From")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitDecl {
    pub attributes: Vec<Attribute>,
    pub private: bool,
    pub name: Ident,
    /// A trait's own parameters, written after its name: `Item` in
    /// `trait Iterator<Item>`. A trait carries its parameters rather than
    /// naming one result, because an associated type would be a type a
    /// caller has to learn before it can call.
    pub type_params: Vec<TypeParam>,
    /// The methods the trait asks for, and the ones it answers for itself.
    /// A method with no body is required: every `impl` must bring one.
    pub methods: Vec<FnDecl>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NamespaceDecl {
    /// What the `c_import` block promised: headers, libraries, flags, defines.
    /// Empty for the namespaces a program gathers from its packages, which
    /// are assembled by the driver and never written.
    pub setup: Vec<CSetup>,
    pub private: bool,
    pub name: Ident,
    /// A `mod ns;` says the namespace exists and nothing else. The body of an
    /// imported file arrives filled in: a `package`'s declarations, under the
    /// name the import wrote.
    pub decls: Vec<Decl>,
    pub span: Span,
}

/// One line of a `c_import` block. The block is the whole C setup: nothing
/// outside the braces reaches the header or the link.
#[derive(Clone, Debug, PartialEq)]
pub enum CSetup {
    Include {
        header: String,
        span: Span,
    },
    Link {
        library: String,
        span: Span,
    },
    Flag {
        flag: String,
        span: Span,
    },
    PkgConfig {
        package: String,
        span: Span,
    },
    Define {
        name: String,
        value: String,
        span: Span,
    },
}

impl CSetup {
    pub fn span(&self) -> Span {
        match self {
            CSetup::Include { span, .. }
            | CSetup::Link { span, .. }
            | CSetup::Flag { span, .. }
            | CSetup::PkgConfig { span, .. }
            | CSetup::Define { span, .. } => *span,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternBlock {
    pub abi: String,
    pub attributes: Vec<Attribute>,
    pub private: bool,
    pub functions: Vec<FnDecl>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decl {
    Fn(FnDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Const(ConstDecl),
    Global(GlobalDecl),
    TypeAlias(TypeAliasDecl),
    Trait(TraitDecl),
    Impl(ImplDecl),
    Namespace(NamespaceDecl),
    Extern(ExternBlock),
    Error { span: Span },
}

impl Decl {
    /// The name a declaration writes, when it writes one.
    pub fn name(&self) -> Option<&Ident> {
        match self {
            Decl::Fn(decl) => Some(&decl.name),
            Decl::Struct(decl) => Some(&decl.name),
            Decl::Enum(decl) => Some(&decl.name),
            Decl::Const(decl) => Some(&decl.name),
            Decl::Global(decl) => Some(&decl.name),
            Decl::TypeAlias(decl) => Some(&decl.name),
            Decl::Trait(decl) => Some(&decl.name),
            Decl::Namespace(decl) => Some(&decl.name),
            Decl::Impl(_) | Decl::Extern(_) | Decl::Error { .. } => None,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            Decl::Fn(decl) => decl.span,
            Decl::Struct(decl) => decl.span,
            Decl::Enum(decl) => decl.span,
            Decl::Const(decl) => decl.span,
            Decl::Global(decl) => decl.span,
            Decl::TypeAlias(decl) => decl.span,
            Decl::Trait(decl) => decl.span,
            Decl::Impl(decl) => decl.span,
            Decl::Namespace(decl) => decl.span,
            Decl::Extern(decl) => decl.span,
            Decl::Error { span } => *span,
        }
    }

    pub fn attributes(&self) -> &[Attribute] {
        match self {
            Decl::Fn(decl) => &decl.attributes,
            Decl::Struct(decl) => &decl.attributes,
            Decl::Enum(decl) => &decl.attributes,
            Decl::Const(decl) => &decl.attributes,
            Decl::Global(decl) => &decl.attributes,
            Decl::Trait(decl) => &decl.attributes,
            Decl::Extern(decl) => &decl.attributes,
            Decl::Namespace(_) | Decl::TypeAlias(_) | Decl::Impl(_) | Decl::Error { .. } => &[],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub package: Option<Ident>,
    pub imports: Vec<Import>,
    pub decls: Vec<Decl>,
}

/// A declaration and the module it lives in, if any. `home` is written the way
/// a use would write it — `math.`, `std/io.`, or nothing at all for the file
/// that was named on the command line — so a name and its `home` say the one
/// name everything else knows the declaration by.
#[derive(Clone, Debug)]
pub struct Scoped<'a> {
    /// The module a declaration lives in, written the way a use writes it. One
    /// string per module, shared by every declaration in it: a build that walks
    /// nine thousand declarations should spend nine thousand shared handles on
    /// it, not nine thousand copies of the same word.
    pub home: std::sync::Arc<str>,
    pub decl: &'a Decl,
}

impl Program {
    /// Every declaration in the program, including the ones a module body
    /// holds, each with the place it must be named from to be reached.
    /// The one word a module's declarations are known by, shared by all of them.
    fn word(home: &str) -> std::sync::Arc<str> {
        // An empty home is the top of the program, and it names nothing: an
        // `Arc` of nothing allocates no cell either.
        std::sync::Arc::from(home)
    }

    pub fn scoped(&self) -> Vec<Scoped<'_>> {
        let mut out = Vec::new();
        Program::collect_scoped(&self.decls, "", &mut out);
        out
    }

    fn collect_scoped<'a>(decls: &'a [Decl], home: &str, out: &mut Vec<Scoped<'a>>) {
        let named = Program::word(home);
        for decl in decls {
            let named = named.clone();
            match decl {
                Decl::Namespace(module) => {
                    // The module itself is a declaration too: `mod c;` says
                    // nothing else, and a module with a body still names the
                    // place its contents live.
                    out.push(Scoped { home: named, decl });
                    let nested = if home.is_empty() {
                        format!("{}.", module.name.name)
                    } else {
                        format!("{home}{}.", module.name.name)
                    };
                    Program::collect_scoped(&module.decls, &nested, out);
                }
                other => out.push(Scoped {
                    home: named,
                    decl: other,
                }),
            }
        }
    }

    pub fn functions(&self) -> impl Iterator<Item = &FnDecl> {
        self.decls.iter().filter_map(|decl| match decl {
            Decl::Fn(function) => Some(function),
            _ => None,
        })
    }

    pub fn methods(&self) -> impl Iterator<Item = &FnDecl> {
        self.decls
            .iter()
            .filter_map(|decl| match decl {
                Decl::Impl(impl_block) => Some(impl_block.methods.iter()),
                _ => None,
            })
            .flatten()
    }

    pub fn structs(&self) -> impl Iterator<Item = &StructDecl> {
        self.decls.iter().filter_map(|decl| match decl {
            Decl::Struct(decl) => Some(decl),
            _ => None,
        })
    }

    pub fn enums(&self) -> impl Iterator<Item = &EnumDecl> {
        self.decls.iter().filter_map(|decl| match decl {
            Decl::Enum(decl) => Some(decl),
            _ => None,
        })
    }

    pub fn find_function(&self, name: &str) -> Option<&FnDecl> {
        self.functions().find(|f| f.name.name == name)
    }

    /// One function, reached by the name a call would use to ask for it:
    /// `map` where it stands, `algo.map` from anywhere else. A program that
    /// answers to two of them answers with the first, as it does everywhere.
    pub fn function_named(&self, named: &str) -> Option<&FnDecl> {
        let (homes, last) = match named.rsplit_once('.') {
            Some((homes, last)) => (homes, last),
            None => ("", named),
        };
        let decls = if homes.is_empty() {
            &self.decls
        } else {
            self.namespace(homes)?
        };
        self.fn_in(decls, last)
    }

    /// The same walk with the function in hand to write to.
    pub fn function_named_mut(&mut self, named: &str) -> Option<&mut FnDecl> {
        let (homes, last) = match named.rsplit_once('.') {
            Some((homes, last)) => (homes, last),
            None => ("", named),
        };
        let mut decls = &mut self.decls;
        if !homes.is_empty() {
            for home in homes.split('.') {
                decls = decls.iter_mut().find_map(|decl| match decl {
                    Decl::Namespace(namespace) if namespace.name.name == home => {
                        Some(&mut namespace.decls)
                    }
                    _ => None,
                })?;
            }
        }
        decls.iter_mut().find_map(|decl| match decl {
            Decl::Fn(function) if function.name.name == last => Some(function),
            _ => None,
        })
    }

    fn namespace(&self, homes: &str) -> Option<&Vec<Decl>> {
        let mut decls = &self.decls;
        for home in homes.split('.') {
            decls = decls.iter().find_map(|decl| match decl {
                Decl::Namespace(namespace) if namespace.name.name == home => Some(&namespace.decls),
                _ => None,
            })?;
        }
        Some(decls)
    }

    fn fn_in<'a>(&'a self, decls: &'a [Decl], name: &str) -> Option<&'a FnDecl> {
        decls.iter().find_map(|decl| match decl {
            Decl::Fn(function) if function.name.name == name => Some(function),
            _ => None,
        })
    }

    pub fn find_struct(&self, name: &str) -> Option<&StructDecl> {
        self.structs().find(|s| s.name.name == name)
    }

    pub fn find_enum(&self, name: &str) -> Option<&EnumDecl> {
        self.enums().find(|e| e.name.name == name)
    }
}
