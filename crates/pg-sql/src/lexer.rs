//! Enough lexing to know what is code and what is not in PostgreSQL's SQL:
//! strings (`'…'`, `E'…'`, `$tag$…$tag$`), quoted names and comments, which
//! nest, may hold anything, a `;` included.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Space,
    /// `-- …` to the end of the line
    LineComment,
    /// `/* … */`, which nests
    BlockComment,
    /// `'…'` with `''` inside, `E'…'` with backslash escapes too, or a
    /// dollar-quoted `$$…$$` / `$tag$…$tag$`
    String,
    /// `"…"` with `""` inside
    Quoted,
    /// A keyword or an identifier: letters, digits, `_` and `$`
    Word,
    Number,
    /// `$1`, or the editor's `:name`
    Param,
    /// Any other character, or `::`
    Punct,
}

impl TokenKind {
    /// Whether the token is code: only code can end a statement
    pub fn is_code(self) -> bool {
        matches!(self, TokenKind::Word | TokenKind::Number | TokenKind::Param | TokenKind::Punct)
    }

    pub fn is_trivia(self) -> bool {
        matches!(self, TokenKind::Space | TokenKind::LineComment | TokenKind::BlockComment)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    /// Byte range in the text
    pub range: Range<usize>,
    /// A string, quoted name or comment the text ends inside of
    pub unterminated: bool,
}

pub fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let token = next(text, at);
        at = token.range.end;
        tokens.push(token);
    }
    tokens
}

fn next(text: &str, start: usize) -> Token {
    let rest = &text[start..];
    let c = rest.chars().next().expect("start is on a char boundary");
    let token = |kind, len: Option<usize>| Token {
        kind,
        range: start..len.map_or(text.len(), |l| start + l),
        unterminated: len.is_none(),
    };
    if c.is_whitespace() {
        return token(TokenKind::Space, Some(rest.find(|c: char| !c.is_whitespace()).unwrap_or(rest.len())));
    }
    if rest.starts_with("--") {
        return token(TokenKind::LineComment, Some(rest.find('\n').unwrap_or(rest.len())));
    }
    if rest.starts_with("/*") {
        return token(TokenKind::BlockComment, block_comment(rest));
    }
    if c == '\'' {
        return token(TokenKind::String, quoted(rest, b'\'', false));
    }
    if c == '"' {
        return token(TokenKind::Quoted, quoted(rest, b'"', false));
    }
    // E'…' takes backslash escapes; the letter is part of the string
    if (c == 'e' || c == 'E') && rest[1..].starts_with('\'') {
        return token(TokenKind::String, quoted(&rest[1..], b'\'', true).map(|l| l + 1));
    }
    if c == '$' {
        let digits = rest[1..].find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len() - 1);
        if digits > 0 {
            return token(TokenKind::Param, Some(1 + digits));
        }
        if let Some(tag) = dollar_tag(rest) {
            return token(TokenKind::String, rest[tag.len()..].find(tag).map(|end| tag.len() + end + tag.len()));
        }
        return token(TokenKind::Punct, Some(1));
    }
    if c.is_alphabetic() || c == '_' {
        let len = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(rest.len());
        return token(TokenKind::Word, Some(len));
    }
    if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
        let len = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).unwrap_or(rest.len());
        return token(TokenKind::Number, Some(len));
    }
    if rest.starts_with("::") {
        return token(TokenKind::Punct, Some(2));
    }
    if c == ':' && rest[1..].starts_with(|c: char| c.is_alphabetic() || c == '_') {
        let len = 1 + rest[1..].find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len() - 1);
        return token(TokenKind::Param, Some(len));
    }
    token(TokenKind::Punct, Some(c.len_utf8()))
}

/// The length of a comment that starts `text`, nested ones inside it
fn block_comment(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut i = 0;
    while i + 1 < bytes.len() {
        match &bytes[i..i + 2] {
            b"/*" => {
                depth += 1;
                i += 2;
            }
            b"*/" => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// The length of a `quote`-delimited literal that starts `text`, where a
/// doubled quote is one, and with `escapes` a backslash escapes what follows
fn quoted(text: &str, quote: u8, escapes: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if escapes => i += 2,
            b if b == quote => {
                if bytes.get(i + 1) == Some(&quote) {
                    i += 2;
                } else {
                    return Some(i + 1);
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// `$$` or `$tag$` at the start of `text`: a tag is an identifier without `$`
fn dollar_tag(text: &str) -> Option<&str> {
    let rest = &text[1..];
    let len = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
    let tag = &rest[..len];
    if tag.starts_with(|c: char| c.is_ascii_digit()) || !rest[len..].starts_with('$') {
        return None;
    }
    Some(&text[..len + 2])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(TokenKind, &str)> {
        tokenize(text).into_iter().filter(|t| t.kind != TokenKind::Space).map(|t| (t.kind, &text[t.range])).collect()
    }

    #[test]
    fn strings_hold_anything() {
        use TokenKind::*;
        assert_eq!(kinds("'it''s;'"), [(String, "'it''s;'")]);
        assert_eq!(kinds(r"E'a\'b;' x"), [(String, r"E'a\'b;'"), (Word, "x")]);
        // Without E a backslash is just a character
        assert_eq!(kinds(r"'a\' x"), [(String, r"'a\'"), (Word, "x")]);
        assert_eq!(kinds("$$ a; 'b $$ ;"), [(String, "$$ a; 'b $$"), (Punct, ";")]);
        assert_eq!(kinds("$fn$ $$; $fn$"), [(String, "$fn$ $$; $fn$")]);
        assert_eq!(kinds(r#""a "" b;""#), [(Quoted, r#""a "" b;""#)]);
    }

    #[test]
    fn comments_nest() {
        use TokenKind::*;
        assert_eq!(kinds("/* a /* b */ ; */ x"), [(BlockComment, "/* a /* b */ ; */"), (Word, "x")]);
        assert!(tokenize("/* a /* b */").last().unwrap().unterminated);
        assert_eq!(kinds("-- a;\nx"), [(LineComment, "-- a;"), (Word, "x")]);
    }

    #[test]
    fn parameters_casts_and_words() {
        use TokenKind::*;
        assert_eq!(kinds("$1::int"), [(Param, "$1"), (Punct, "::"), (Word, "int")]);
        assert_eq!(kinds("x = :id"), [(Word, "x"), (Punct, "="), (Param, ":id")]);
        assert_eq!(kinds("a$b e"), [(Word, "a$b"), (Word, "e")]);
        assert_eq!(kinds("$ $1a"), [(Punct, "$"), (Param, "$1"), (Word, "a")]);
        assert!(tokenize("$tag$ never closed").last().unwrap().unterminated);
        assert!(tokenize("'open").last().unwrap().unterminated);
    }
}
