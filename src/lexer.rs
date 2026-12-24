mod error;
#[cfg(test)]
mod fuzz;

use std::{iter::Peekable, str::CharIndices};

pub(crate) use error::{Error, Result};

use crate::ast::Position;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TokenKind {
    Name(Box<str>),
    Integer(u64),
    Float(f64),
    Proc,
    Func,
    Struct,
    Enum,
    Match,
    Raw,
    Pub,
    Import,
    Let,
    Mut,
    If,
    Else,
    While,
    Break,
    Continue,
    Return,
    Defer,
    True,
    False,
    Symbol(&'static str),
    /// A string literal, with its escapes read.
    Str(Box<str>),
    /// The C text inside the braces of a `raw` block, which is not Gruv.
    CBody(Box<str>),
    End,
}

#[derive(Debug)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) position: Position,
}

/// Longest first, so that `<=` is never read as `<` followed by `=`.
const SYMBOLS: &[&str] = &[
    "::", "=>", "+%", "+=", "-=", "*=", "/=", "%=", "==", "!=", "<=", ">=", "&&", "||", "+", "-",
    "*", "/", "%", "=", "<", ">", "!", "(", ")", "{", "}", ",", ":", ";", "@", "&", ".", "#", "?",
];

/// The result always ends with exactly one [`TokenKind::End`].
pub(crate) fn lex(source: &str) -> Result<Vec<Token>> {
    let mut lexer = Lexer {
        source,
        offset: 0,
        position: Position { line: 1, col: 1 },
        raw: RawState::Outside,
    };
    let mut tokens = Vec::new();
    loop {
        lexer.skip_trivia();
        let token = lexer.token()?;
        let done = token.kind == TokenKind::End;
        let opens_c_body = lexer.opens_c_body(&token.kind);
        tokens.push(token);
        if opens_c_body {
            tokens.push(lexer.c_body()?);
            let position = lexer.position;
            tokens.push(Token {
                kind: TokenKind::Symbol("}"),
                position,
            });
            lexer.advance(1);
        }
        if done {
            return Ok(tokens);
        }
    }
}

/// Where the lexer is in a `raw` block or the header of a raw function, whose `{` opens C text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawState {
    Outside,
    /// The token before is `raw`.
    AfterRaw,
    /// In `raw name(params) Type`, this many parentheses deep.
    Header(u32),
}

/// Invariant: `offset` is a character boundary of `source`, at most its length.
struct Lexer<'a> {
    source: &'a str,
    offset: usize,
    position: Position,
    raw: RawState,
}

impl<'a> Lexer<'a> {
    /// Follows the tokens to know whether the one just read is the `{` that opens C text.
    fn opens_c_body(&mut self, kind: &TokenKind) -> bool {
        let (next, opens) = match (self.raw, kind) {
            (RawState::AfterRaw | RawState::Header(0), TokenKind::Symbol("{")) => {
                (RawState::Outside, true)
            }
            // a `proc` after `raw` is a mistake the parser reports, and its C text is still C
            (RawState::AfterRaw, TokenKind::Proc | TokenKind::Name(_)) => {
                (RawState::Header(0), false)
            }
            (RawState::Header(_), TokenKind::Symbol("}" | ";") | TokenKind::End) => {
                (RawState::Outside, false)
            }
            (RawState::Header(depth), TokenKind::Symbol("(")) => {
                (RawState::Header(depth + 1), false)
            }
            (RawState::Header(depth), TokenKind::Symbol(")")) => {
                (RawState::Header(depth.saturating_sub(1)), false)
            }
            (RawState::Header(depth), _) => (RawState::Header(depth), false),
            (_, TokenKind::Raw) => (RawState::AfterRaw, false),
            _ => (RawState::Outside, false),
        };
        self.raw = next;
        opens
    }

    fn rest(&self) -> &'a str {
        &self.source[self.offset..]
    }

    fn advance(&mut self, bytes: usize) -> &'a str {
        let taken = &self.rest()[..bytes];
        for c in taken.chars() {
            if c == '\n' {
                self.position.line += 1;
                self.position.col = 1;
            } else {
                self.position.col += 1;
            }
        }
        self.offset += bytes;
        self.check_invariants();
        taken
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        self.advance(rest.find(|c| !f(c)).unwrap_or(rest.len()))
    }

    fn skip_trivia(&mut self) {
        loop {
            self.take_while(char::is_whitespace);
            if !self.rest().starts_with("//") {
                return;
            }
            self.take_while(|c| c != '\n');
        }
    }

    fn token(&mut self) -> Result<Token> {
        let position = self.position;
        let kind = match self.rest().chars().next() {
            None => TokenKind::End,
            Some(c) if c.is_ascii_digit() => self.number()?,
            Some(c) if c.is_ascii_alphabetic() || c == '_' => self.word(),
            Some('"') => self.string()?,
            Some(c) => self
                .symbol()
                .ok_or(Error::UnexpectedCharacter(position, c))?,
        };
        Ok(Token { kind, position })
    }

    /// A string literal. It ends on its line, and `\n`, `\t`, `\r`, `\0`, `\\` and `\"` are
    /// the escapes.
    fn string(&mut self) -> Result<TokenKind> {
        let start = self.position;
        self.advance(1);
        let mut text = String::new();
        loop {
            let position = self.position;
            let Some(c) = self.rest().chars().next().filter(|c| *c != '\n') else {
                return Err(Error::UnterminatedString(start));
            };
            self.advance(c.len_utf8());
            match c {
                '"' => return Ok(TokenKind::Str(text.into())),
                '\\' => text.push(self.escape(position)?),
                other => text.push(other),
            }
        }
    }

    /// The character an escape stands for, after its `\`.
    fn escape(&mut self, position: Position) -> Result<char> {
        let escaped = self.rest().chars().next();
        let decoded = match escaped {
            Some('n') => '\n',
            Some('t') => '\t',
            Some('r') => '\r',
            Some('0') => '\0',
            Some('\\') => '\\',
            Some('"') => '"',
            _ => return Err(Error::BadEscape(position)),
        };
        self.advance(1);
        Ok(decoded)
    }

    fn number(&mut self) -> Result<TokenKind> {
        let position = self.position;
        let rest = self.rest();
        let whole = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let fraction = rest[whole..].strip_prefix('.').map_or(0, |after| {
            after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len())
        });
        if fraction == 0 {
            let digits = self.advance(whole);
            let value = digits
                .parse()
                .map_err(|_| Error::IntegerTooLarge(position))?;
            return Ok(TokenKind::Integer(value));
        }
        let text = self.advance(whole + 1 + fraction);
        match text.parse::<f64>() {
            Ok(value) if value.is_finite() => Ok(TokenKind::Float(value)),
            _ => Err(Error::InvalidFloat(position)),
        }
    }

    fn word(&mut self) -> TokenKind {
        match self.take_while(|c| c.is_ascii_alphanumeric() || c == '_') {
            "proc" => TokenKind::Proc,
            "func" => TokenKind::Func,
            "struct" => TokenKind::Struct,
            "enum" => TokenKind::Enum,
            "match" => TokenKind::Match,
            "raw" => TokenKind::Raw,
            "pub" => TokenKind::Pub,
            "import" => TokenKind::Import,
            "let" => TokenKind::Let,
            "mut" => TokenKind::Mut,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "while" => TokenKind::While,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "return" => TokenKind::Return,
            "defer" => TokenKind::Defer,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            name => TokenKind::Name(name.into()),
        }
    }

    fn symbol(&mut self) -> Option<TokenKind> {
        let symbol = SYMBOLS
            .iter()
            .find(|symbol| self.rest().starts_with(*symbol))?;
        self.advance(symbol.len());
        Some(TokenKind::Symbol(symbol))
    }

    /// Reads the C text up to the `}` that closes it, which is left unread. Braces inside C
    /// strings, character literals and comments don't count.
    fn c_body(&mut self) -> Result<Token> {
        let position = self.position;
        let rest = self.rest();
        let mut depth = 1_u32;
        let mut chars = rest.char_indices().peekable();
        while let Some((index, c)) = chars.next() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                '"' | '\'' => skip_quoted(&mut chars, c),
                '/' if matches!(chars.peek(), Some((_, '/'))) => skip_line_comment(&mut chars),
                '/' if matches!(chars.peek(), Some((_, '*'))) => skip_block_comment(&mut chars),
                _ => {}
            }
            if depth == 0 {
                let body = self.advance(index);
                return Ok(Token {
                    kind: TokenKind::CBody(body.into()),
                    position,
                });
            }
        }
        Err(Error::UnterminatedCBlock(position))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            self.source.is_char_boundary(self.offset),
            "the lexer only ever stops between characters"
        );
    }
}

/// Skips what is left of a C string or character literal, up to its closing quote.
fn skip_quoted(chars: &mut Peekable<CharIndices<'_>>, quote: char) {
    while let Some((_, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == quote {
            return;
        }
    }
}

fn skip_line_comment(chars: &mut Peekable<CharIndices<'_>>) {
    while chars.next_if(|(_, next)| *next != '\n').is_some() {}
}

fn skip_block_comment(chars: &mut Peekable<CharIndices<'_>>) {
    let mut previous = ' ';
    for (_, c) in chars.by_ref() {
        if previous == '*' && c == '/' {
            return;
        }
        previous = c;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<TokenKind> {
        lex(source)
            .unwrap()
            .into_iter()
            .map(|token| token.kind)
            .collect()
    }

    #[test]
    fn longest_symbol_wins() {
        assert_eq!(
            kinds("+% <= <"),
            [
                TokenKind::Symbol("+%"),
                TokenKind::Symbol("<="),
                TokenKind::Symbol("<"),
                TokenKind::End
            ],
            "two-character operators are one token"
        );
    }

    #[test]
    fn comments_are_skipped() {
        assert_eq!(
            kinds("// a\n1 // b"),
            [TokenKind::Integer(1), TokenKind::End],
            "only the 1"
        );
    }

    #[test]
    fn positions_count_lines() {
        let tokens = lex("a\n  b").unwrap();
        assert_eq!(
            tokens[1].position,
            Position { line: 2, col: 3 },
            "b is on the second line"
        );
    }

    fn c_text(source: &str) -> Option<Box<str>> {
        lex(source)
            .unwrap()
            .into_iter()
            .find_map(|token| match token.kind {
                TokenKind::CBody(text) => Some(text),
                _ => None,
            })
    }

    #[test]
    fn c_text_ends_at_the_matching_brace() {
        let text = c_text("raw { if (x) { y(\"}\"); } /* } */ // }\n z('}'); }");
        assert_eq!(
            text.as_deref(),
            Some(" if (x) { y(\"}\"); } /* } */ // }\n z('}'); "),
            "braces in strings, characters and comments don't count"
        );
    }

    #[test]
    fn a_block_without_raw_before_it_is_not_c_text() {
        assert_eq!(
            c_text("proc f() { if x { y } }"),
            None,
            "only the braces after `raw` hold C"
        );
    }

    #[test]
    fn a_raw_function_has_c_text_after_its_header() {
        let text = c_text("raw f(a: &Point, b: i32) @i32 { return a->x + b; } proc g() { }");
        assert_eq!(
            text.as_deref(),
            Some(" return a->x + b; "),
            "the brace after the signature opens the C text, and the next proc is Gruv"
        );
    }

    #[test]
    fn a_string_literal_reads_its_escapes() {
        assert_eq!(
            kinds("\"a\\n\\\"b\""),
            [TokenKind::Str("a\n\"b".into()), TokenKind::End],
            "the escapes become the characters"
        );
    }

    #[test]
    fn a_string_cannot_run_past_its_line() {
        assert!(
            matches!(lex("\"abc\nd\""), Err(Error::UnterminatedString(_))),
            "a newline ends the line before the quote"
        );
        assert!(
            matches!(lex("\"a\\qb\""), Err(Error::BadEscape(_))),
            "`\\q` is not an escape"
        );
    }

    #[test]
    fn unterminated_c_text_is_an_error() {
        assert!(
            matches!(lex("raw { int x;"), Err(Error::UnterminatedCBlock(_))),
            "the closing brace is missing"
        );
    }

    #[test]
    fn huge_integer_is_an_error() {
        assert!(
            matches!(lex("99999999999999999999"), Err(Error::IntegerTooLarge(_))),
            "it does not fit in a u64"
        );
    }
}
