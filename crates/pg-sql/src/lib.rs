//! PostgreSQL's SQL text, as the editor needs it: where each statement
//! starts and ends, what it is, and the parameters it takes.
//!
//! Statements end at a `;` outside strings, quoted names and comments. There
//! is no `SET TERM`: a function's body is a dollar-quoted string, or a
//! `BEGIN ATOMIC … END` block the splitter reads through. A line starting
//! with a backslash is a psql command, which ends with the line. Ranges are
//! byte offsets into the text.

mod kind;
pub mod lexer;

use std::ops::Range;

pub use kind::kind;
use lexer::{tokenize, Token, TokenKind};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Statement {
    /// From the first to the last character of code, comments around it and
    /// the `;` left out
    pub range: Range<usize>,
    /// Up to the end of its `;`, or `range.end` without one
    pub span_end: usize,
    pub kind: StatementKind,
    /// Ends inside a string, a quoted name or a comment
    pub unterminated_literal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementKind {
    /// For the server
    Sql,
    /// A psql command (`\connect`, `\set`, …): no server takes it
    Psql,
}

/// Splits a script into its statements
pub fn split(text: &str) -> Vec<Statement> {
    let tokens = tokenize(text);
    let mut statements = Vec::new();
    // The statement being read starts at this token
    let mut first = 0;
    let mut i = 0;
    // Inside a BEGIN ATOMIC body: the depth of its BEGIN and CASE blocks
    let mut depth = 0;
    while i < tokens.len() {
        let t = &tokens[i];
        // A psql command at the start of a statement runs to the end of its line
        if t.kind == TokenKind::Punct && &text[t.range.clone()] == "\\" && code_before(&tokens[first..i]).is_none() {
            let end = text[t.range.start..].find('\n').map_or(text.len(), |n| t.range.start + n);
            let range = t.range.start..text[t.range.start..end].trim_end().len() + t.range.start;
            statements.push(Statement { range, span_end: end, kind: StatementKind::Psql, unterminated_literal: false });
            i = tokens.partition_point(|t| t.range.start < end);
            first = i;
            continue;
        }
        if t.kind == TokenKind::Word {
            let word = &text[t.range.clone()];
            if depth > 0 {
                if word.eq_ignore_ascii_case("case") || word.eq_ignore_ascii_case("begin") {
                    depth += 1;
                } else if word.eq_ignore_ascii_case("end") {
                    depth -= 1;
                }
            } else if word.eq_ignore_ascii_case("begin")
                && next_word(text, &tokens[i + 1..]).is_some_and(|w| w.eq_ignore_ascii_case("atomic"))
                && defines_routine(text, &tokens[first..i])
            {
                depth = 1;
            }
        }
        if depth == 0 && t.kind == TokenKind::Punct && &text[t.range.clone()] == ";" {
            if let Some(s) = statement(&tokens[first..i], t.range.end) {
                statements.push(s);
            }
            first = i + 1;
        }
        i += 1;
    }
    if let Some(s) = statement(&tokens[first..], text.len()) {
        statements.push(s);
    }
    statements
}

/// The first token that is not space or a comment
fn code_before(tokens: &[Token]) -> Option<&Token> {
    tokens.iter().find(|t| !t.kind.is_trivia())
}

fn next_word<'a>(text: &'a str, tokens: &[Token]) -> Option<&'a str> {
    code_before(tokens).filter(|t| t.kind == TokenKind::Word).map(|t| &text[t.range.clone()])
}

/// Whether the statement so far is a `CREATE [OR REPLACE] FUNCTION` or
/// `PROCEDURE`, whose body may be a `BEGIN ATOMIC` block
fn defines_routine(text: &str, tokens: &[Token]) -> bool {
    let words: Vec<String> = tokens
        .iter()
        .filter(|t| !t.kind.is_trivia())
        .take(4)
        .map(|t| text[t.range.clone()].to_ascii_lowercase())
        .collect();
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    matches!(
        w.as_slice(),
        ["create", "or", "replace", "function" | "procedure"] | ["create", "function" | "procedure", ..]
    )
}

/// The statement made of `tokens`, or `None` if they hold no code
fn statement(tokens: &[Token], span_end: usize) -> Option<Statement> {
    let inside: Vec<&Token> = tokens.iter().filter(|t| !t.kind.is_trivia()).collect();
    let range = inside.first()?.range.start..inside.last()?.range.end;
    let unterminated_literal = tokens.iter().any(|t| t.unterminated);
    Some(Statement { range, span_end, kind: StatementKind::Sql, unterminated_literal })
}

/// A statement's parameters, ready to bind: `sql` with every `:name`
/// replaced by a `$n`, and the name of each `$n` in order (`None` for one
/// written as `$n`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Parameters {
    pub sql: String,
    pub names: Vec<Option<String>>,
}

/// Finds a statement's parameters. PostgreSQL takes `$1`, `$2`…; `:name` is
/// the editor's, and each name takes the next number after the `$n`s
/// written, the same one every time it appears. `a[1:n]` is a slice, not a
/// parameter. A routine's body and a `PREPARE` hold `$n`s of their own, so
/// those take none from the client.
pub fn parameters(statement: &str) -> Parameters {
    let tokens = tokenize(statement);
    let first: Vec<String> = tokens
        .iter()
        .filter(|t| !t.kind.is_trivia())
        .take(2)
        .map(|t| statement[t.range.clone()].to_ascii_lowercase())
        .collect();
    let own = matches!(first.first().map(String::as_str), Some("prepare"))
        || matches!(first.as_slice(), [a, _] if a == "create") && defines_routine(statement, &tokens);
    if own {
        return Parameters { sql: statement.to_string(), names: Vec::new() };
    }
    let params: Vec<&Token> = tokens
        .iter()
        .enumerate()
        .filter(|(i, t)| {
            t.kind == TokenKind::Param && (statement[t.range.clone()].starts_with('$') || !slice(&tokens[..*i], t))
        })
        .map(|(_, t)| t)
        .collect();
    let mut names: Vec<Option<String>> = Vec::new();
    for t in params.iter().filter(|t| statement[t.range.clone()].starts_with('$')) {
        let n: usize = statement[t.range.start + 1..t.range.end].parse().unwrap_or(0);
        if n > names.len() && n <= 65535 {
            names.resize(n, None);
        }
    }
    let mut sql = String::with_capacity(statement.len());
    let mut at = 0;
    for t in params.iter().filter(|t| statement[t.range.clone()].starts_with(':')) {
        let name = statement[t.range.start + 1..t.range.end].to_lowercase();
        let n = match names.iter().position(|n| n.as_deref() == Some(&name)) {
            Some(i) => i + 1,
            None => {
                names.push(Some(name));
                names.len()
            }
        };
        sql.push_str(&statement[at..t.range.start]);
        sql.push_str(&format!("${n}"));
        at = t.range.end;
    }
    sql.push_str(&statement[at..]);
    Parameters { sql, names }
}

/// Whether the `:name` right after `before` is the upper bound of an array
/// slice: written against a number, a name or a closing bracket
fn slice(before: &[Token], param: &Token) -> bool {
    before.last().is_some_and(|t| {
        t.range.end == param.range.start
            && (matches!(t.kind, TokenKind::Word | TokenKind::Number | TokenKind::Quoted | TokenKind::Param))
    })
}

/// A statement's text without its values, for showing what a server runs
/// without the data in it: every string and number is a `?`, and comments
/// and runs of spaces are one space.
pub fn normalize(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut space = false;
    for token in tokenize(sql) {
        if token.kind.is_trivia() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
        }
        space = false;
        match token.kind {
            TokenKind::String | TokenKind::Number => out.push('?'),
            _ => out.push_str(&sql[token.range]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str) -> Vec<&str> {
        split(text).into_iter().map(|s| &text[s.range]).collect()
    }

    #[test]
    fn splits_at_semicolons_outside_literals() {
        let text = "select ';' as a; -- one;\n/* two; */ select $$;$$, \"x;\" from t;\n\n  select 3  ";
        // Comments before a statement are not part of it
        assert_eq!(texts(text), ["select ';' as a", "select $$;$$, \"x;\" from t", "select 3"]);
        let all = split(text);
        assert_eq!(all[0].span_end, text.find("a;").unwrap() + 2);
        assert_eq!(all[2].span_end, text.len());
        assert!(split(";;  ;").is_empty());
    }

    #[test]
    fn a_function_body_is_one_statement() {
        let text = "create function f() returns int language plpgsql as $body$\nbegin\n  return 1;\nend;\n$body$;\nselect f();";
        assert_eq!(texts(text).len(), 2);
        let atomic = "CREATE OR REPLACE FUNCTION g(a int) RETURNS int LANGUAGE sql\nBEGIN ATOMIC\n  select case when a > 0 then 1 else 0 end;\n  select 2;\nEND;\nselect g(1)";
        assert_eq!(texts(atomic), [&atomic[..atomic.find("END;").unwrap() + 3], "select g(1)"]);
        // A transaction's BEGIN is not a body
        assert_eq!(texts("begin; select 1; commit").len(), 3);
    }

    #[test]
    fn psql_commands_end_with_their_line() {
        let text = "\\connect other\nselect 1;\n  \\set x 1 \nselect 2";
        let all = split(text);
        assert_eq!(
            all.iter().map(|s| (s.kind, &text[s.range.clone()])).collect::<Vec<_>>(),
            [
                (StatementKind::Psql, "\\connect other"),
                (StatementKind::Sql, "select 1"),
                (StatementKind::Psql, "\\set x 1"),
                (StatementKind::Sql, "select 2"),
            ]
        );
        // Inside a statement a backslash is just a character
        assert_eq!(texts("select 1 \\ 2;").len(), 1);
    }

    #[test]
    fn an_unterminated_literal_is_flagged() {
        assert!(split("select 'open; select 2").last().unwrap().unterminated_literal);
        assert!(split("select $$ open").last().unwrap().unterminated_literal);
        assert!(!split("select 1; select 2").iter().any(|s| s.unterminated_literal));
    }

    #[test]
    fn names_become_numbers_after_the_written_ones() {
        let p = parameters("select * from t where a = $2 and b = :name and c = :Other and d = :NAME");
        assert_eq!(p.sql, "select * from t where a = $2 and b = $3 and c = $4 and d = $3");
        assert_eq!(p.names, [None, None, Some("name".into()), Some("other".into())]);
    }

    #[test]
    fn what_is_not_a_parameter() {
        let none = |sql: &str| assert_eq!(parameters(sql), Parameters { sql: sql.into(), names: vec![] }, "{sql}");
        none("select a::int, b[1:n], c[x:y], '$1 :a', \"$1\", $$ :a $$ from t -- :a $1");
        none("select data ? 'key' from t");
        none("create function f(int) returns int language sql return $1 + :x");
        none("prepare q as select $1");
        assert_eq!(parameters("select :a").names, [Some("a".to_string())]);
        assert_eq!(parameters("select x from t where y in (:a, :b)").names.len(), 2);
    }

    #[test]
    fn a_normalized_statement_keeps_no_value() {
        assert_eq!(
            normalize(
                "select * from t -- why\n where a = 'x''y' and b = E'\\'' and c = $q$z;$q$ and d = 12.5 and e = $1"
            ),
            "select * from t where a = ? and b = ? and c = ? and d = ? and e = $1"
        );
    }
}
