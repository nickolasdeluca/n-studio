//! What a statement is, from its first words: enough for the editor to know
//! a COMMIT typed in it from a query. `pg-sql` reads statements properly;
//! this needs only the start.

use db_types::StatementType;

/// The statement's first words, lower case, past spaces and comments
fn words(sql: &str, count: usize) -> Vec<String> {
    let mut rest = sql;
    let mut words = Vec::new();
    while words.len() < count {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, r)| r);
            continue;
        }
        if rest.starts_with("/*") {
            // Comments nest in PostgreSQL
            let mut depth = 0;
            let mut end = rest.len();
            let bytes = rest.as_bytes();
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
                            end = i;
                            break;
                        }
                    }
                    _ => i += 1,
                }
            }
            rest = &rest[end..];
            continue;
        }
        let word: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if word.is_empty() {
            break;
        }
        rest = &rest[word.len()..];
        words.push(word.to_lowercase());
    }
    words
}

/// What the statement is
pub(crate) fn kind(sql: &str) -> StatementType {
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

/// Whether the statement may have a plan to show
pub(crate) fn explainable(kind: StatementType) -> bool {
    matches!(kind, StatementType::Select | StatementType::Insert | StatementType::Update | StatementType::Delete)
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
        assert_eq!(kind(""), StatementType::Other);
    }
}
