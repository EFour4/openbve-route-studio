//! Tokenizer, parser, validator, and zero-state evaluator for `.animated`
//! formulas.
//!
//! openBVE animated objects control their translation, rotation, texture shift
//! and state through small pure formulas written in either functional notation
//! (`Min[a, b]`, `If[cond, x, y]`) or infix notation (`a + b`, `value == 0`).
//! This module implements both notations with one canonical abstract syntax
//! tree so that, for example, `Minus[value]` and `-value` evaluate identically
//! and compare equal.
//!
//! # Language summary
//!
//! * Numbers use decimal notation, optionally with a leading `.` or an
//!   exponent (`1`, `0.5`, `.25`, `1e-3`).
//! * Identifiers are case-insensitive and may be indexed
//!   (`speed[0]`, `doors[-1]`, `pluginState[271]`, `trackDistance[car]`).
//! * Function names are case-insensitive. The recognised functions are
//!   `Plus`, `Subtract`, `Times`, `Divide`, `Equal`, `Unequal`, `Less`,
//!   `Greater`, `LessEqual`, `GreaterEqual`, `Not`, `And`, `Or`, `Xor`, `Minus`,
//!   `Reciprocal`, `Power`, `Quotient`, `Mod`, `Min`, `Max`, `Abs`, `Sign`,
//!   `Floor`, `Ceiling`, `Round`, `Random`, `RandomInt`, `Exp`, `Log`, `Sqrt`,
//!   `Sin`, `Cos`, `Tan`, `ArcTan` and `If`.
//! * Infix operators, from highest to lowest precedence, are: unary minus,
//!   `/`, `*`, `+`/`-`, comparisons (`==`, `!=`, `<`, `>`, `<=`, `>=`), `!`,
//!   `&`, `^` (exclusive or, *not* exponentiation) and `|`. Operators of equal
//!   precedence associate left to right. Parentheses and bracket argument lists
//!   override precedence.
//! * Every value is an `f64`. Comparisons and logical operations return `1`
//!   for true and `0` for false, treating any non-zero operand as true.
//!
//! # Evaluation rules
//!
//! * Division, reciprocal, quotient and modulo by zero return `0`.
//! * `Quotient[a, b]` is `floor(a / b)` and `Mod[a, b]` is
//!   `a - b * floor(a / b)`.
//! * `Power[0, b]` is always `1` (even `Power[0, 0]`), a negative base always
//!   returns `0`, and extra arguments form a right-associative chain matching
//!   openBVE's postfix notation (for example `Power[2,3,2]` is `2^(3^2)`).
//! * `Round` rounds halfway cases to the nearest even integer.
//! * Any intermediate or final non-finite, indeterminate or non-real result
//!   (overflow, `Log` of a non-positive value, `Sqrt` of a negative value,
//!   `Tan` at an odd multiple of pi/2, ...) becomes `0`.
//! * `If[condition, when_true, when_false]` evaluates only the selected branch.
//! * `Random` and `RandomInt` are deterministic in this static evaluator: they
//!   return their first (minimum) argument, or `0` when called without
//!   arguments.
//! * Unknown variables evaluate to `0`; [`FunctionContext`] supplies all
//!   runtime values. The one built-in constant is the bare identifier `pi`,
//!   which defaults to the mathematical constant and can be overridden through
//!   the context.
//! * `If` is the only function with lazy argument evaluation; pure expressions
//!   cannot observe the evaluation order otherwise.
//!
//! # Intentional differences from the legacy C# parser
//!
//! The historical openBVE infix-to-functional converter had several quirks
//! (for example it rejected `a * -b` even though its own formal grammar allows
//! it, and it parsed chained operators right-to-left). This implementation
//! follows the documented precedence table with standard left associativity:
//! unary minus is accepted wherever an operand is expected (so `a * -b` is
//! valid), and `/` binds tighter than `*`, as documented.
//!
//! All token and error offsets are **byte** offsets into the formula string.

use std::collections::BTreeMap;
use std::fmt;

/// A single lexed token of an openBVE formula.
#[derive(Clone, Debug, PartialEq)]
pub struct FunctionToken {
    /// Lexical category and payload of the token.
    pub kind: FunctionTokenKind,
    /// Zero-based byte offset of the token in the original formula.
    pub offset: usize,
    /// Length of the token in bytes.
    pub length: usize,
}

/// Lexical categories produced by [`tokenize_function`].
#[derive(Clone, Debug, PartialEq)]
pub enum FunctionTokenKind {
    /// A numeric literal, e.g. `1`, `0.25`, `.5` or `1e-3`.
    Number(f64),
    /// An identifier or function name, with its original spelling preserved.
    Identifier(String),
    /// The `+` operator.
    Plus,
    /// The `-` operator (binary subtraction or unary negation).
    Minus,
    /// The `*` operator.
    Star,
    /// The `/` operator.
    Slash,
    /// The `==` operator.
    Equal,
    /// The `!=` operator.
    NotEqual,
    /// The `<` operator.
    Less,
    /// The `>` operator.
    Greater,
    /// The `<=` operator.
    LessEqual,
    /// The `>=` operator.
    GreaterEqual,
    /// The `!` logical-not operator.
    Not,
    /// The `&` logical-and operator.
    And,
    /// The `|` logical-or operator.
    Or,
    /// The `^` logical-exclusive-or operator (not exponentiation).
    Xor,
    /// `(`.
    LeftParen,
    /// `)`.
    RightParen,
    /// `[`.
    LeftBracket,
    /// `]`.
    RightBracket,
    /// `,`.
    Comma,
}

/// Error returned by formula tokenisation, parsing and validation.
///
/// The error carries a human-readable `message` and the zero-based **byte**
/// position in the formula at which the problem was detected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionError {
    /// Human-readable explanation of the problem.
    pub message: String,
    /// Zero-based byte offset into the formula.
    pub position: usize,
}

impl FunctionError {
    /// Creates a formula error with a message and zero-based byte position.
    #[must_use]
    pub fn new(message: impl Into<String>, position: usize) -> Self {
        Self {
            message: message.into(),
            position,
        }
    }

    /// Returns the human-readable explanation.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the zero-based byte position of the error.
    #[must_use]
    pub const fn position(&self) -> usize {
        self.position
    }
}

impl fmt::Display for FunctionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at byte {})", self.message, self.position)
    }
}

impl std::error::Error for FunctionError {}

/// Tokenises an openBVE formula into a flat list of tokens.
///
/// Whitespace (ASCII or Unicode) is ignored. An empty or whitespace-only input
/// produces an empty token list; [`parse_function`] rejects it as an empty
/// formula. Malformed numbers and characters that are not part of the language
/// are reported as [`FunctionError`] with a byte offset.
pub fn tokenize_function(source: &str) -> Result<Vec<FunctionToken>, FunctionError> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte >= 0x80 {
            let Some(character) = source[index..].chars().next() else {
                return Err(FunctionError::new(
                    "unexpected non-UTF-8 byte in formula",
                    index,
                ));
            };
            if character.is_whitespace() {
                index += character.len_utf8();
                continue;
            }
            return Err(FunctionError::new(
                format!("unexpected character `{character}`"),
                index,
            ));
        }
        let start = index;
        if byte.is_ascii_digit()
            || (byte == b'.' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit))
        {
            let end = scan_number(source, start)?;
            let text = &source[start..end];
            let value = text
                .parse::<f64>()
                .map_err(|_| FunctionError::new(format!("malformed number `{text}`"), start))?;
            tokens.push(FunctionToken {
                kind: FunctionTokenKind::Number(value),
                offset: start,
                length: end - start,
            });
            index = end;
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let mut end = index + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            tokens.push(FunctionToken {
                kind: FunctionTokenKind::Identifier(source[start..end].to_owned()),
                offset: start,
                length: end - start,
            });
            index = end;
            continue;
        }
        let next = bytes.get(index + 1).copied();
        let (kind, length) = match byte {
            b'+' => (FunctionTokenKind::Plus, 1),
            b'-' => (FunctionTokenKind::Minus, 1),
            b'*' => (FunctionTokenKind::Star, 1),
            b'/' => (FunctionTokenKind::Slash, 1),
            b'=' if next == Some(b'=') => (FunctionTokenKind::Equal, 2),
            b'=' => {
                return Err(FunctionError::new(
                    "unexpected character `=`; use `==` for equality",
                    start,
                ));
            }
            b'!' if next == Some(b'=') => (FunctionTokenKind::NotEqual, 2),
            b'!' => (FunctionTokenKind::Not, 1),
            b'<' if next == Some(b'=') => (FunctionTokenKind::LessEqual, 2),
            b'<' => (FunctionTokenKind::Less, 1),
            b'>' if next == Some(b'=') => (FunctionTokenKind::GreaterEqual, 2),
            b'>' => (FunctionTokenKind::Greater, 1),
            b'&' => (FunctionTokenKind::And, 1),
            b'|' => (FunctionTokenKind::Or, 1),
            b'^' => (FunctionTokenKind::Xor, 1),
            b'(' => (FunctionTokenKind::LeftParen, 1),
            b')' => (FunctionTokenKind::RightParen, 1),
            b'[' => (FunctionTokenKind::LeftBracket, 1),
            b']' => (FunctionTokenKind::RightBracket, 1),
            b',' => (FunctionTokenKind::Comma, 1),
            _ => {
                let character = source[start..].chars().next().unwrap_or('?');
                return Err(FunctionError::new(
                    format!("unexpected character `{character}`"),
                    start,
                ));
            }
        };
        tokens.push(FunctionToken {
            kind,
            offset: start,
            length,
        });
        index += length;
    }
    Ok(tokens)
}

/// Scans a decimal number starting at `start`, returning its exclusive end.
///
/// The caller guarantees that `source[start..]` begins with a digit, or with a
/// `.` immediately followed by a digit. Exponents are accepted when they have
/// at least one digit. Trailing `.`, letters or underscores are rejected as a
/// malformed number so that `1.2.3`, `1e` and `12abc` never tokenise as two
/// adjacent values.
fn scan_number(source: &str, start: usize) -> Result<usize, FunctionError> {
    let bytes = source.as_bytes();
    let mut index = start;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
    }
    if index < bytes.len() && (bytes[index] == b'e' || bytes[index] == b'E') {
        index += 1;
        if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
            index += 1;
        }
        let exponent_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == exponent_start {
            return Err(FunctionError::new(
                format!("malformed number `{}`", &source[start..index]),
                start,
            ));
        }
    }
    if let Some(next) = bytes.get(index) {
        if next.is_ascii_alphanumeric() || *next == b'_' || *next == b'.' {
            let end = source[index..]
                .char_indices()
                .find(|(_, character)| {
                    !(character.is_ascii_alphanumeric() || *character == '_' || *character == '.')
                })
                .map_or(source.len(), |(offset, _)| index + offset);
            return Err(FunctionError::new(
                format!("malformed number `{}`", &source[start..end]),
                start,
            ));
        }
    }
    Ok(index)
}

/// The built-in openBVE formula functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Builtin {
    Plus,
    Subtract,
    Times,
    Divide,
    Equal,
    Unequal,
    Less,
    Greater,
    LessEqual,
    GreaterEqual,
    Not,
    And,
    Or,
    Xor,
    Minus,
    Reciprocal,
    Power,
    Quotient,
    Mod,
    Min,
    Max,
    Abs,
    Sign,
    Floor,
    Ceiling,
    Round,
    Random,
    RandomInt,
    Exp,
    Log,
    Sqrt,
    Sin,
    Cos,
    Tan,
    ArcTan,
    If,
}

impl Builtin {
    /// Resolves a case-insensitive function name.
    fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "plus" => Some(Self::Plus),
            "subtract" => Some(Self::Subtract),
            "times" => Some(Self::Times),
            "divide" => Some(Self::Divide),
            "equal" => Some(Self::Equal),
            "unequal" => Some(Self::Unequal),
            "less" => Some(Self::Less),
            "greater" => Some(Self::Greater),
            "lessequal" => Some(Self::LessEqual),
            "greaterequal" => Some(Self::GreaterEqual),
            "not" => Some(Self::Not),
            "and" => Some(Self::And),
            "or" => Some(Self::Or),
            "xor" => Some(Self::Xor),
            "minus" => Some(Self::Minus),
            "reciprocal" => Some(Self::Reciprocal),
            "power" => Some(Self::Power),
            "quotient" => Some(Self::Quotient),
            "mod" => Some(Self::Mod),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "abs" => Some(Self::Abs),
            "sign" => Some(Self::Sign),
            "floor" => Some(Self::Floor),
            "ceiling" => Some(Self::Ceiling),
            "round" => Some(Self::Round),
            "random" => Some(Self::Random),
            "randomint" => Some(Self::RandomInt),
            "exp" => Some(Self::Exp),
            "log" => Some(Self::Log),
            "sqrt" => Some(Self::Sqrt),
            "sin" => Some(Self::Sin),
            "cos" => Some(Self::Cos),
            "tan" => Some(Self::Tan),
            "arctan" => Some(Self::ArcTan),
            "if" => Some(Self::If),
            _ => None,
        }
    }

    /// Canonical spelling used in diagnostics.
    const fn name(self) -> &'static str {
        match self {
            Self::Plus => "Plus",
            Self::Subtract => "Subtract",
            Self::Times => "Times",
            Self::Divide => "Divide",
            Self::Equal => "Equal",
            Self::Unequal => "Unequal",
            Self::Less => "Less",
            Self::Greater => "Greater",
            Self::LessEqual => "LessEqual",
            Self::GreaterEqual => "GreaterEqual",
            Self::Not => "Not",
            Self::And => "And",
            Self::Or => "Or",
            Self::Xor => "Xor",
            Self::Minus => "Minus",
            Self::Reciprocal => "Reciprocal",
            Self::Power => "Power",
            Self::Quotient => "Quotient",
            Self::Mod => "Mod",
            Self::Min => "Min",
            Self::Max => "Max",
            Self::Abs => "Abs",
            Self::Sign => "Sign",
            Self::Floor => "Floor",
            Self::Ceiling => "Ceiling",
            Self::Round => "Round",
            Self::Random => "Random",
            Self::RandomInt => "RandomInt",
            Self::Exp => "Exp",
            Self::Log => "Log",
            Self::Sqrt => "Sqrt",
            Self::Sin => "Sin",
            Self::Cos => "Cos",
            Self::Tan => "Tan",
            Self::ArcTan => "ArcTan",
            Self::If => "If",
        }
    }

    /// Validates the number of arguments supplied to this function.
    fn check_arity(self, count: usize) -> Result<(), String> {
        let valid = match self {
            Self::Plus | Self::Times | Self::And | Self::Or | Self::Xor | Self::Power => true,
            Self::Min | Self::Max => count >= 2,
            Self::Random | Self::RandomInt => matches!(count, 0 | 2 | 3),
            Self::Subtract
            | Self::Divide
            | Self::Equal
            | Self::Unequal
            | Self::Less
            | Self::Greater
            | Self::LessEqual
            | Self::GreaterEqual
            | Self::Quotient
            | Self::Mod => count == 2,
            Self::If => count == 3,
            Self::Minus
            | Self::Reciprocal
            | Self::Not
            | Self::Abs
            | Self::Sign
            | Self::Floor
            | Self::Ceiling
            | Self::Round
            | Self::Exp
            | Self::Log
            | Self::Sqrt
            | Self::Sin
            | Self::Cos
            | Self::Tan
            | Self::ArcTan => count == 1,
        };
        if valid {
            return Ok(());
        }
        let expected = match self {
            Self::Min | Self::Max => "at least 2 arguments",
            Self::Random | Self::RandomInt => "0, 2, or 3 arguments",
            Self::If => "exactly 3 arguments",
            Self::Subtract
            | Self::Divide
            | Self::Equal
            | Self::Unequal
            | Self::Less
            | Self::Greater
            | Self::LessEqual
            | Self::GreaterEqual
            | Self::Quotient
            | Self::Mod => "exactly 2 arguments",
            _ => "exactly 1 argument",
        };
        Err(format!(
            "`{}` expects {expected}, but got {count}",
            self.name()
        ))
    }
}

/// The canonical abstract syntax tree behind a [`FunctionExpr`].
#[derive(Clone, Debug, PartialEq)]
enum Expr {
    /// A numeric literal.
    Number(f64),
    /// A variable, optionally indexed by a single expression.
    Variable {
        /// Lower-cased variable name.
        name: String,
        /// Optional index expression (`speed[0]`, `trackDistance[car]`).
        index: Option<Box<Expr>>,
    },
    /// A call to a built-in function.
    Call {
        /// Resolved function.
        function: Builtin,
        /// Argument expressions.
        args: Vec<Expr>,
    },
}

/// A parsed, validated openBVE formula.
///
/// `FunctionExpr` values are immutable and cheap to evaluate repeatedly. They
/// implement structural [`PartialEq`], so `Minus[value]` and `-value` compare
/// equal; whitespace and identifier casing are not represented in the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct FunctionExpr {
    /// Root of the canonical expression tree.
    root: Expr,
}

/// Parses and validates an openBVE formula.
///
/// Both functional notation (`Min[a, b]`, `If[c, x, y]`) and infix notation
/// (`a / b`, `value == 0`) are accepted and produce the same canonical tree.
/// Empty formulas, malformed numbers, unknown function forms, wrong argument
/// counts, unbalanced brackets and trailing tokens are rejected with a
/// [`FunctionError`] carrying a byte offset.
pub fn parse_function(source: &str) -> Result<FunctionExpr, FunctionError> {
    let tokens = tokenize_function(source)?;
    if tokens.is_empty() {
        return Err(FunctionError::new("formula is empty", 0));
    }
    let mut parser = Parser {
        tokens: &tokens,
        end: source.len(),
        index: 0,
    };
    let root = parser.parse_expression()?;
    if let Some(token) = parser.peek() {
        return Err(FunctionError::new(
            format!(
                "unexpected {} after the end of the expression",
                describe_token(token)
            ),
            token.offset,
        ));
    }
    Ok(FunctionExpr { root })
}

/// Validates an openBVE formula without keeping the parsed expression.
///
/// Equivalent to calling [`parse_function`] and discarding the result.
pub fn validate_function(source: &str) -> Result<(), FunctionError> {
    parse_function(source).map(|_| ())
}

/// Returns a short description of a token for diagnostics.
fn describe_token(token: &FunctionToken) -> String {
    match &token.kind {
        FunctionTokenKind::Number(value) => format!("number `{value}`"),
        FunctionTokenKind::Identifier(name) => format!("identifier `{name}`"),
        FunctionTokenKind::Plus => "`+`".to_owned(),
        FunctionTokenKind::Minus => "`-`".to_owned(),
        FunctionTokenKind::Star => "`*`".to_owned(),
        FunctionTokenKind::Slash => "`/`".to_owned(),
        FunctionTokenKind::Equal => "`==`".to_owned(),
        FunctionTokenKind::NotEqual => "`!=`".to_owned(),
        FunctionTokenKind::Less => "`<`".to_owned(),
        FunctionTokenKind::Greater => "`>`".to_owned(),
        FunctionTokenKind::LessEqual => "`<=`".to_owned(),
        FunctionTokenKind::GreaterEqual => "`>=`".to_owned(),
        FunctionTokenKind::Not => "`!`".to_owned(),
        FunctionTokenKind::And => "`&`".to_owned(),
        FunctionTokenKind::Or => "`|`".to_owned(),
        FunctionTokenKind::Xor => "`^`".to_owned(),
        FunctionTokenKind::LeftParen => "`(`".to_owned(),
        FunctionTokenKind::RightParen => "`)`".to_owned(),
        FunctionTokenKind::LeftBracket => "`[`".to_owned(),
        FunctionTokenKind::RightBracket => "`]`".to_owned(),
        FunctionTokenKind::Comma => "`,`".to_owned(),
    }
}

/// Recursive-descent parser over a token slice.
struct Parser<'a> {
    /// All tokens of the formula.
    tokens: &'a [FunctionToken],
    /// Length in bytes of the original formula (used for end-of-input errors).
    end: usize,
    /// Index of the next token to consume.
    index: usize,
}

impl Parser<'_> {
    /// Returns the next token without consuming it.
    fn peek(&self) -> Option<&FunctionToken> {
        self.tokens.get(self.index)
    }

    /// Returns the kind of the next token without consuming it.
    fn peek_kind(&self) -> Option<&FunctionTokenKind> {
        self.peek().map(|token| &token.kind)
    }

    /// Consumes and returns the next token.
    fn advance(&mut self) -> Option<&FunctionToken> {
        let token = self.tokens.get(self.index);
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    /// Returns the byte position at which the next token starts, or the end of
    /// the formula when the input is exhausted.
    fn position(&self) -> usize {
        self.peek().map_or(self.end, |token| token.offset)
    }

    /// Builds an error at the current parser position.
    fn error_here(&self, message: impl Into<String>) -> FunctionError {
        FunctionError::new(message, self.position())
    }

    /// Describes what the parser is currently looking at.
    fn found(&self) -> String {
        match self.peek() {
            Some(token) => describe_token(token),
            None => "the end of the formula".to_owned(),
        }
    }

    /// Parses a full expression.
    fn parse_expression(&mut self) -> Result<Expr, FunctionError> {
        self.parse_or()
    }

    /// `or_expression := xor_expression ( "|" xor_expression )*`
    fn parse_or(&mut self) -> Result<Expr, FunctionError> {
        let mut left = self.parse_xor()?;
        while matches!(self.peek_kind(), Some(FunctionTokenKind::Or)) {
            self.advance();
            let right = self.parse_xor()?;
            left = call(Builtin::Or, vec![left, right]);
        }
        Ok(left)
    }

    /// `xor_expression := and_expression ( "^" and_expression )*`
    fn parse_xor(&mut self) -> Result<Expr, FunctionError> {
        let mut left = self.parse_and()?;
        while matches!(self.peek_kind(), Some(FunctionTokenKind::Xor)) {
            self.advance();
            let right = self.parse_and()?;
            left = call(Builtin::Xor, vec![left, right]);
        }
        Ok(left)
    }

    /// `and_expression := not_expression ( "&" not_expression )*`
    fn parse_and(&mut self) -> Result<Expr, FunctionError> {
        let mut left = self.parse_not()?;
        while matches!(self.peek_kind(), Some(FunctionTokenKind::And)) {
            self.advance();
            let right = self.parse_not()?;
            left = call(Builtin::And, vec![left, right]);
        }
        Ok(left)
    }

    /// `not_expression := "!" not_expression | comparison_expression`
    ///
    /// `!` binds looser than comparisons (`!a == b` is `!(a == b)`) and tighter
    /// than `&`, matching the documented precedence table.
    fn parse_not(&mut self) -> Result<Expr, FunctionError> {
        if matches!(self.peek_kind(), Some(FunctionTokenKind::Not)) {
            self.advance();
            let operand = self.parse_not()?;
            Ok(call(Builtin::Not, vec![operand]))
        } else {
            self.parse_comparison()
        }
    }

    /// Comparison operators, all left-associative and of equal precedence.
    fn parse_comparison(&mut self) -> Result<Expr, FunctionError> {
        let mut left = self.parse_additive()?;
        loop {
            let function = match self.peek_kind() {
                Some(FunctionTokenKind::Equal) => Builtin::Equal,
                Some(FunctionTokenKind::NotEqual) => Builtin::Unequal,
                Some(FunctionTokenKind::Less) => Builtin::Less,
                Some(FunctionTokenKind::Greater) => Builtin::Greater,
                Some(FunctionTokenKind::LessEqual) => Builtin::LessEqual,
                Some(FunctionTokenKind::GreaterEqual) => Builtin::GreaterEqual,
                _ => break,
            };
            self.advance();
            let right = self.parse_additive()?;
            left = call(function, vec![left, right]);
        }
        Ok(left)
    }

    /// `additive := multiplicative ( ("+" | "-") multiplicative )*`
    fn parse_additive(&mut self) -> Result<Expr, FunctionError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let function = match self.peek_kind() {
                Some(FunctionTokenKind::Plus) => Builtin::Plus,
                Some(FunctionTokenKind::Minus) => Builtin::Subtract,
                _ => break,
            };
            self.advance();
            let right = self.parse_multiplicative()?;
            left = call(function, vec![left, right]);
        }
        Ok(left)
    }

    /// `multiplicative := division ( "*" division )*`
    fn parse_multiplicative(&mut self) -> Result<Expr, FunctionError> {
        let mut left = self.parse_division()?;
        while matches!(self.peek_kind(), Some(FunctionTokenKind::Star)) {
            self.advance();
            let right = self.parse_division()?;
            left = call(Builtin::Times, vec![left, right]);
        }
        Ok(left)
    }

    /// `division := unary ( "/" unary )*`
    ///
    /// Division binds tighter than multiplication per the openBVE precedence
    /// table.
    fn parse_division(&mut self) -> Result<Expr, FunctionError> {
        let mut left = self.parse_unary()?;
        while matches!(self.peek_kind(), Some(FunctionTokenKind::Slash)) {
            self.advance();
            let right = self.parse_unary()?;
            left = call(Builtin::Divide, vec![left, right]);
        }
        Ok(left)
    }

    /// `unary := "-" unary | primary`
    fn parse_unary(&mut self) -> Result<Expr, FunctionError> {
        if matches!(self.peek_kind(), Some(FunctionTokenKind::Minus)) {
            self.advance();
            let operand = self.parse_unary()?;
            Ok(call(Builtin::Minus, vec![operand]))
        } else {
            self.parse_primary()
        }
    }

    /// Parses a number, variable, function call or parenthesised expression.
    fn parse_primary(&mut self) -> Result<Expr, FunctionError> {
        let Some(token) = self.peek().cloned() else {
            return Err(self.error_here(format!("expected an expression, found {}", self.found())));
        };
        match token.kind {
            FunctionTokenKind::Number(value) => {
                self.advance();
                Ok(Expr::Number(value))
            }
            FunctionTokenKind::Identifier(name) => {
                self.advance();
                if matches!(self.peek_kind(), Some(FunctionTokenKind::LeftBracket)) {
                    self.advance();
                    let args = self.parse_arguments()?;
                    if let Some(function) = Builtin::from_name(&name) {
                        function
                            .check_arity(args.len())
                            .map_err(|message| FunctionError::new(message, token.offset))?;
                        Ok(Expr::Call { function, args })
                    } else if args.len() == 1 {
                        let mut args = args.into_iter();
                        let Some(index) = args.next() else {
                            return Err(FunctionError::new(
                                format!("indexed variable `{name}` is missing its index"),
                                token.offset,
                            ));
                        };
                        Ok(Expr::Variable {
                            name: name.to_ascii_lowercase(),
                            index: Some(Box::new(index)),
                        })
                    } else {
                        Err(FunctionError::new(
                            format!(
                                "unknown function `{name}` with {} argument(s); unknown indexed variables take exactly one index",
                                args.len()
                            ),
                            token.offset,
                        ))
                    }
                } else {
                    Ok(Expr::Variable {
                        name: name.to_ascii_lowercase(),
                        index: None,
                    })
                }
            }
            FunctionTokenKind::LeftParen => {
                self.advance();
                let expression = self.parse_expression()?;
                match self.peek_kind() {
                    Some(FunctionTokenKind::RightParen) => {
                        self.advance();
                        Ok(expression)
                    }
                    _ => Err(self
                        .error_here(format!("expected `)` to close `(`, found {}", self.found()))),
                }
            }
            _ => Err(self.error_here(format!(
                "expected an expression, found {}",
                describe_token(&token)
            ))),
        }
    }

    /// Parses the comma-separated argument list after `[`, consuming `]`.
    fn parse_arguments(&mut self) -> Result<Vec<Expr>, FunctionError> {
        let mut args = Vec::new();
        if matches!(self.peek_kind(), Some(FunctionTokenKind::RightBracket)) {
            self.advance();
            return Ok(args);
        }
        loop {
            args.push(self.parse_expression()?);
            match self.peek_kind() {
                Some(FunctionTokenKind::Comma) => {
                    self.advance();
                }
                Some(FunctionTokenKind::RightBracket) => {
                    self.advance();
                    return Ok(args);
                }
                _ => {
                    return Err(self.error_here(format!(
                        "expected `,` or `]` in the argument list, found {}",
                        self.found()
                    )));
                }
            }
        }
    }
}

/// Builds a function call expression.
fn call(function: Builtin, args: Vec<Expr>) -> Expr {
    Expr::Call { function, args }
}

/// Runtime variable values for formula evaluation.
///
/// Every variable defaults to `0.0`; variables that were never set therefore
/// evaluate to zero. The bare identifier `pi` is the one built-in constant
/// (π) and is only overridden when the context explicitly sets `"pi"`. Variable
/// names are case-insensitive and surrounding whitespace is ignored. Indexed
/// variables are stored using their canonical textual key, e.g. `"speed[0]"`,
/// `"doors[-1]"` or `"pluginState[271]"`; [`FunctionContext::with_indexed_variable`]
/// and [`FunctionContext::set_indexed_variable`] offer a typed alternative.
///
/// ```
/// use bve_formats::function::{parse_function, FunctionContext};
///
/// let context = FunctionContext::new()
///     .with_variable("speed", 12.5)
///     .with_variable("doors[-1]", 0.75);
/// let speed = parse_function("speed * 2")?;
/// assert!((speed.evaluate(&context) - 25.0).abs() < 1e-12);
/// let door = parse_function("doors[-1]")?;
/// assert!((door.evaluate(&context) - 0.75).abs() < 1e-12);
/// # Ok::<(), bve_formats::function::FunctionError>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FunctionContext {
    /// Canonical (lower-cased) variable key to value.
    variables: BTreeMap<String, f64>,
}

impl FunctionContext {
    /// Creates an empty context in which every variable is zero.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a copy of this context with one variable set (builder style).
    ///
    /// `name` is case-insensitive and may be a plain variable (`"speed"`) or an
    /// indexed key (`"speed[0]"`, `"doors[-1]"`).
    #[must_use]
    pub fn with_variable(mut self, name: impl AsRef<str>, value: f64) -> Self {
        self.set_variable(name, value);
        self
    }

    /// Sets one variable, replacing any previous value.
    ///
    /// `name` is case-insensitive and may be a plain variable or an indexed key
    /// written in the form `name[index]`.
    pub fn set_variable(&mut self, name: impl AsRef<str>, value: f64) {
        self.variables
            .insert(canonical_variable_key(name.as_ref()), value);
    }

    /// Returns a copy of this context with one indexed variable set.
    #[must_use]
    pub fn with_indexed_variable(mut self, name: &str, index: i64, value: f64) -> Self {
        self.set_indexed_variable(name, index, value);
        self
    }

    /// Sets one indexed variable, replacing any previous value.
    pub fn set_indexed_variable(&mut self, name: &str, index: i64, value: f64) {
        let key = format!("{}[{index}]", name.trim().to_ascii_lowercase());
        self.variables.insert(key, value);
    }

    /// Returns the value of a variable, or `0.0` when it has not been set.
    #[must_use]
    pub fn get_variable(&self, name: impl AsRef<str>) -> f64 {
        self.variables
            .get(&canonical_variable_key(name.as_ref()))
            .copied()
            .unwrap_or(0.0)
    }

    /// Returns the value of an indexed variable, or `0.0` when it has not been
    /// set.
    #[must_use]
    pub fn get_indexed_variable(&self, name: &str, index: i64) -> f64 {
        self.lookup_indexed(name, index)
    }

    /// Looks up a lower-cased variable name; unknown names read as zero.
    fn lookup(&self, name: &str) -> f64 {
        self.variables.get(name).copied().unwrap_or(0.0)
    }

    /// Returns whether a lower-cased variable name was explicitly set.
    fn contains(&self, name: &str) -> bool {
        self.variables.contains_key(name)
    }

    /// Looks up an indexed variable; unknown indices read as zero.
    fn lookup_indexed(&self, name: &str, index: i64) -> f64 {
        let key = format!("{name}[{index}]");
        self.variables.get(&key).copied().unwrap_or(0.0)
    }
}

/// Canonicalises a variable key: lower-cased, trimmed, with numeric bracket
/// indices reduced to their canonical integer spelling.
fn canonical_variable_key(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some(open) = trimmed.find('[') else {
        return trimmed.to_ascii_lowercase();
    };
    if !trimmed.ends_with(']') {
        return trimmed.to_ascii_lowercase();
    }
    let name = trimmed[..open].trim();
    let index = trimmed[open + 1..trimmed.len() - 1].trim();
    match index.parse::<i64>() {
        Ok(parsed) => format!("{}[{parsed}]", name.to_ascii_lowercase()),
        Err(_) => trimmed.to_ascii_lowercase(),
    }
}

/// Returns `value` when it is finite, and `0.0` otherwise.
///
/// openBVE treats infinity, indeterminate values and non-real results as zero;
/// applying this after every operation keeps intermediate values finite too.
fn guard(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

impl FunctionExpr {
    /// Context keys consumed by this expression, including literal subscripts.
    pub fn referenced_variables(&self) -> std::collections::BTreeSet<String> {
        self.referenced_variables_at(&FunctionContext::new())
    }

    /// Resolve indexed inputs using the evaluator's rounding rules. A changing
    /// subscript such as `doors[car]` reports both `car` and the selected door key.
    pub fn referenced_variables_at(
        &self,
        context: &FunctionContext,
    ) -> std::collections::BTreeSet<String> {
        fn walk(n: &Expr, context: &FunctionContext, out: &mut std::collections::BTreeSet<String>) {
            match n {
                Expr::Number(_) => (),
                Expr::Variable { name, index } => {
                    let mut key = name.clone();
                    if let Some(e) = index {
                        walk(e, context, out);
                        let i = eval_expr(e, context).round_ties_even();
                        key = format!("{name}[{}]", i as i64);
                    }
                    out.insert(key);
                }
                Expr::Call { args, .. } => {
                    for a in args {
                        walk(a, context, out)
                    }
                }
            }
        }
        let mut out = Default::default();
        walk(&self.root, context, &mut out);
        out
    }

    /// Whether evaluating this syntax tree may read the simulation context.
    pub fn is_dynamic(&self) -> bool {
        fn dynamic(node: &Expr) -> bool {
            match node {
                Expr::Variable { .. } => true,
                Expr::Number(_) => false,
                Expr::Call { args, .. } => args.iter().any(dynamic),
            }
        }
        dynamic(&self.root)
    }

    /// Evaluates the formula against `context`.
    ///
    /// The result is always finite: any non-finite, indeterminate or non-real
    /// intermediate or final value becomes `0.0`. Unknown variables evaluate to
    /// `0.0`.
    #[must_use]
    pub fn evaluate(&self, context: &FunctionContext) -> f64 {
        guard(eval_expr(&self.root, context))
    }

    /// Evaluates the formula against an all-zero context.
    #[must_use]
    pub fn evaluate_zero(&self) -> f64 {
        self.evaluate(&FunctionContext::new())
    }

    /// Evaluates a state-selection formula.
    ///
    /// The result is rounded to the nearest integer with halfway cases rounded
    /// to the nearest even integer (the same rule as `Round`). `Some(index)` is
    /// returned only when `0 <= index < state_count`; otherwise the object is
    /// hidden and `None` is returned. A `state_count` of zero always yields
    /// `None`.
    #[must_use]
    pub fn evaluate_state(&self, context: &FunctionContext, state_count: usize) -> Option<usize> {
        if state_count == 0 {
            return None;
        }
        let rounded = self.evaluate(context).round_ties_even();
        if (0.0..state_count as f64).contains(&rounded) {
            Some(rounded as usize)
        } else {
            None
        }
    }

    /// Evaluates a state-selection formula against an all-zero context.
    #[must_use]
    pub fn evaluate_state_zero(&self, state_count: usize) -> Option<usize> {
        self.evaluate_state(&FunctionContext::new(), state_count)
    }
}

/// Evaluates one expression node against `context`.
fn eval_expr(expr: &Expr, context: &FunctionContext) -> f64 {
    match expr {
        Expr::Number(value) => guard(*value),
        Expr::Variable { name, index } => match index {
            None => {
                if name == "pi" && !context.contains(name) {
                    std::f64::consts::PI
                } else {
                    guard(context.lookup(name))
                }
            }
            Some(index_expr) => {
                let index = eval_expr(index_expr, context);
                if !index.is_finite() {
                    return 0.0;
                }
                let rounded = index.round_ties_even();
                if !(i64::MIN as f64..=i64::MAX as f64).contains(&rounded) {
                    return 0.0;
                }
                guard(context.lookup_indexed(name, rounded as i64))
            }
        },
        Expr::Call { function, args } => eval_call(*function, args, context),
    }
}

/// Evaluates the first argument, or `0.0` when there is none.
fn eval_first(args: &[Expr], context: &FunctionContext) -> f64 {
    args.first().map_or(0.0, |arg| eval_expr(arg, context))
}

/// Evaluates the first two arguments, padding missing ones with `0.0`.
fn eval_pair(args: &[Expr], context: &FunctionContext) -> (f64, f64) {
    let first = eval_first(args, context);
    let second = args.get(1).map_or(0.0, |arg| eval_expr(arg, context));
    (first, second)
}

/// Applies one step of the `Power` chain.
///
/// `Power[0, b]` is `1` for every `b` (including `0` and negative values); any
/// negative base yields `0`; a negative exponent yields `0` for positive bases
/// because the documentation requires a non-negative exponent.
fn power_step(base: f64, exponent: f64) -> f64 {
    if base == 0.0 {
        1.0
    } else if base < 0.0 || exponent < 0.0 {
        0.0
    } else if exponent == 0.0 {
        1.0
    } else {
        guard(base.powf(exponent))
    }
}

/// Tan with openBVE's indeterminate-point guard.
///
/// `Tan` returns `0` instead of a huge finite number at odd multiples of pi/2,
/// which the documentation treats as a non-real/indeterminate result.
fn tan_value(value: f64) -> f64 {
    let turns = value / std::f64::consts::PI;
    let distance = turns - turns.floor() - 0.5;
    let epsilon = value.abs().floor() * 1.384_626_433_832_79e-16;
    if distance >= -epsilon && distance <= epsilon {
        0.0
    } else {
        guard(value.tan())
    }
}

/// Evaluates a built-in function call.
fn eval_call(function: Builtin, args: &[Expr], context: &FunctionContext) -> f64 {
    match function {
        Builtin::Plus => {
            let mut accumulator = 0.0;
            for arg in args {
                accumulator = guard(accumulator + eval_expr(arg, context));
            }
            accumulator
        }
        Builtin::Times => {
            let mut accumulator = 1.0;
            for arg in args {
                accumulator = guard(accumulator * eval_expr(arg, context));
            }
            accumulator
        }
        Builtin::Subtract => {
            let (a, b) = eval_pair(args, context);
            guard(a - b)
        }
        Builtin::Divide => {
            let (a, b) = eval_pair(args, context);
            if b == 0.0 {
                0.0
            } else {
                guard(a / b)
            }
        }
        Builtin::Equal => {
            let (a, b) = eval_pair(args, context);
            if a == b {
                1.0
            } else {
                0.0
            }
        }
        Builtin::Unequal => {
            let (a, b) = eval_pair(args, context);
            if a != b {
                1.0
            } else {
                0.0
            }
        }
        Builtin::Less => {
            let (a, b) = eval_pair(args, context);
            if a < b {
                1.0
            } else {
                0.0
            }
        }
        Builtin::Greater => {
            let (a, b) = eval_pair(args, context);
            if a > b {
                1.0
            } else {
                0.0
            }
        }
        Builtin::LessEqual => {
            let (a, b) = eval_pair(args, context);
            if a <= b {
                1.0
            } else {
                0.0
            }
        }
        Builtin::GreaterEqual => {
            let (a, b) = eval_pair(args, context);
            if a >= b {
                1.0
            } else {
                0.0
            }
        }
        Builtin::Not => {
            if eval_first(args, context) == 0.0 {
                1.0
            } else {
                0.0
            }
        }
        Builtin::And => {
            let mut result = true;
            for arg in args {
                let value = eval_expr(arg, context) != 0.0;
                result = result && value;
            }
            if result {
                1.0
            } else {
                0.0
            }
        }
        Builtin::Or => {
            let mut result = false;
            for arg in args {
                let value = eval_expr(arg, context) != 0.0;
                result = result || value;
            }
            if result {
                1.0
            } else {
                0.0
            }
        }
        Builtin::Xor => {
            let mut result = false;
            for arg in args {
                result ^= eval_expr(arg, context) != 0.0;
            }
            if result {
                1.0
            } else {
                0.0
            }
        }
        Builtin::Minus => guard(-eval_first(args, context)),
        Builtin::Reciprocal => {
            let value = eval_first(args, context);
            if value == 0.0 {
                0.0
            } else {
                guard(1.0 / value)
            }
        }
        Builtin::Power => {
            // openBVE converts `Power[a,b,c]` to postfix `a b c power power`,
            // which is right-associative: a^(b^c).
            let mut arguments = args.iter().rev();
            let Some(last) = arguments.next() else {
                return 1.0;
            };
            let mut accumulator = eval_expr(last, context);
            for argument in arguments {
                accumulator = power_step(eval_expr(argument, context), accumulator);
            }
            accumulator
        }
        Builtin::Quotient => {
            let (a, b) = eval_pair(args, context);
            if b == 0.0 {
                0.0
            } else {
                let quotient = a / b;
                if quotient.is_finite() {
                    guard(quotient.floor())
                } else {
                    0.0
                }
            }
        }
        Builtin::Mod => {
            let (a, b) = eval_pair(args, context);
            if b == 0.0 {
                0.0
            } else {
                let quotient = a / b;
                if quotient.is_finite() {
                    guard(a - b * quotient.floor())
                } else {
                    0.0
                }
            }
        }
        Builtin::Min => {
            let mut accumulator = eval_first(args, context);
            for arg in args.iter().skip(1) {
                let value = eval_expr(arg, context);
                if value < accumulator {
                    accumulator = value;
                }
            }
            accumulator
        }
        Builtin::Max => {
            let mut accumulator = eval_first(args, context);
            for arg in args.iter().skip(1) {
                let value = eval_expr(arg, context);
                if value > accumulator {
                    accumulator = value;
                }
            }
            accumulator
        }
        Builtin::Abs => guard(eval_first(args, context).abs()),
        Builtin::Sign => {
            let value = eval_first(args, context);
            if value > 0.0 {
                1.0
            } else if value < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        Builtin::Floor => guard(eval_first(args, context).floor()),
        Builtin::Ceiling => guard(eval_first(args, context).ceil()),
        Builtin::Round => guard(eval_first(args, context).round_ties_even()),
        Builtin::Random | Builtin::RandomInt => {
            if args.is_empty() {
                0.0
            } else {
                guard(eval_first(args, context))
            }
        }
        Builtin::Exp => guard(eval_first(args, context).exp()),
        Builtin::Log => {
            let value = eval_first(args, context);
            if value <= 0.0 {
                0.0
            } else {
                guard(value.ln())
            }
        }
        Builtin::Sqrt => {
            let value = eval_first(args, context);
            if value < 0.0 {
                0.0
            } else {
                guard(value.sqrt())
            }
        }
        Builtin::Sin => guard(eval_first(args, context).sin()),
        Builtin::Cos => guard(eval_first(args, context).cos()),
        Builtin::Tan => tan_value(eval_first(args, context)),
        Builtin::ArcTan => guard(eval_first(args, context).atan()),
        Builtin::If => {
            let condition = eval_first(args, context);
            let selected = if condition != 0.0 {
                args.get(1)
            } else {
                args.get(2)
            };
            selected.map_or(0.0, |branch| guard(eval_expr(branch, context)))
        }
    }
}
