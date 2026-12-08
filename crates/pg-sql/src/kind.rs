//! What a statement is, from its first words: enough for the editor to tell
//! a COMMIT typed in it from a query.

use db_types::StatementType;

use crate::lexer::{tokenize, TokenKind};

/// The statement's first words, lower case, past spaces, comments and the
/// parentheses of a `(SELECT …) UNION …`
fn words(sql: &str, count: usize) -> Vec<String> {
    tokenize(sql)
        .into_iter()
        .filter(|t| !t.kind.is_trivia())
        .skip_while(|t| &sql[t.range.clone()] == "(")
        .take(count)
        .take_while(|t| t.kind == TokenKind::Word)
        .map(|t| sql[t.range].to_lowercase())
        .collect()
}

/// What the statement is
pub fn kind(sql: &str) -> StatementType {
    let w = words(sql, 3);
    let at = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
    match at(0) {
        "select" | "with" | "values" | "table" | "show" | "explain" | "fetch" => StatementType::Select,
        "insert" => StatementType::Insert,
        "update" => StatementType::Update,
        "delete" => StatementType::Delete,
        "merge" => StatementType::Update,
        "call" | "do" => StatementType::ExecProcedure,
        "create" | "alter" | "drop" | "comment" | "grant" | "revoke" | "truncate" | "reindex" | "cluster"
        | "vacuum" | "analyze" | "refresh" | "security" | "import" | "reassign" => StatementType::Ddl,
        "savepoint" | "release" => StatementType::Savepoint,
        "rollback" | "abort" if is_to_savepoint(&w) => StatementType::Savepoint,
        "commit" | "end" if at(1) != "prepared" => StatementType::Commit,
        "rollback" | "abort" if at(1) != "prepared" => StatementType::Rollback,
        "begin" | "start" => StatementType::StartTransaction,
        _ => StatementType::Other,
    }
}

/// `ROLLBACK [WORK | TRANSACTION] TO …`
fn is_to_savepoint(w: &[String]) -> bool {
    let next = match w.get(1).map(String::as_str) {
        Some("work" | "transaction") => w.get(2),
        _ => w.get(1),
    };
    next.is_some_and(|n| n == "to")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_statements_by_their_start() {
        assert_eq!(kind("  -- a note\n/* a /* nested */ one */ SELECT 1"), StatementType::Select);
        assert_eq!(kind("with x as (delete from t returning *) select * from x"), StatementType::Select);
        assert_eq!(kind("Commit"), StatementType::Commit);
        assert_eq!(kind("end transaction"), StatementType::Commit);
        assert_eq!(kind("rollback"), StatementType::Rollback);
        assert_eq!(kind("ROLLBACK WORK TO SAVEPOINT a"), StatementType::Savepoint);
        assert_eq!(kind("rollback to a"), StatementType::Savepoint);
        assert_eq!(kind("commit prepared 'x'"), StatementType::Other);
        assert_eq!(kind("create table t (id int)"), StatementType::Ddl);
        assert_eq!(kind("do $$ begin end $$"), StatementType::ExecProcedure);
        assert_eq!(kind("((select 1) union select 2)"), StatementType::Select);
        assert_eq!(kind(""), StatementType::Other);
    }
}
