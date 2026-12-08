//! The names an SQL editor completes on PostgreSQL. A relation is called
//! what a statement would call it: bare where the `search_path` finds it,
//! with its schema elsewhere. Read whole, in a few queries.

use std::collections::HashMap;

use db_types::catalog::{Catalog, Column, Key, Named, Reference, Relation, RelationKind, Word};
use db_types::ObjectKind;
use pg_core::{Connection, Result};

use crate::rows;
use crate::tree::own;

const USER_SCHEMA: &str = "n.nspname !~ '^pg_' and n.nspname <> 'information_schema'";

/// The name a statement calls an object by, raw and as written, from the
/// columns `visible, schema, name, quoted schema, quoted name` at `at`
fn word(row: &[Option<String>], at: usize) -> Word {
    let get = |i: usize| row.get(at + i).cloned().flatten().unwrap_or_default();
    if get(0) == "true" {
        Word { name: get(2), sql: get(4) }
    } else {
        Word { name: format!("{}.{}", get(1), get(2)), sql: format!("{}.{}", get(3), get(4)) }
    }
}

pub fn catalog(conn: &Connection) -> Result<Catalog> {
    let relations_sql = format!(
        "select pg_table_is_visible(c.oid), n.nspname, c.relname, quote_ident(n.nspname), quote_ident(c.relname), \
                c.relkind, a.attname, quote_ident(a.attname), format_type(a.atttypid, a.atttypmod), c.oid \
         from pg_class c join pg_namespace n on n.oid = c.relnamespace \
         join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped \
         where c.relkind in ('r', 'p', 'v', 'm', 'f') and not c.relispartition and {USER_SCHEMA} and {} \
         order by c.oid, a.attnum",
        own("pg_class", "c.oid")
    );
    let mut relations: Vec<Relation> = Vec::new();
    let mut by_oid: HashMap<String, usize> = HashMap::new();
    for row in rows(conn, &relations_sql, &[])? {
        let get = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
        let oid = get(9);
        let at = *by_oid.entry(oid).or_insert_with(|| {
            let kind = if matches!(get(5).as_str(), "v" | "m") { RelationKind::View } else { RelationKind::Table };
            let object = Some(format!("{}.{}", get(3), get(4)));
            relations.push(Relation { word: word(&row, 0), kind, columns: Vec::new(), schema: Some(get(1)), object });
            relations.len() - 1
        });
        relations[at].columns.push(Column {
            word: Word { name: get(6), sql: get(7) },
            data_type: get(8),
            key: None,
            key_position: None,
        });
    }

    // The columns of primary keys and unique constraints
    let keys = "select k.conrelid, a.attname, k.contype = 'p', x.i - 1 \
                from pg_constraint k cross join lateral unnest(k.conkey) with ordinality x(n, i) \
                join pg_attribute a on a.attrelid = k.conrelid and a.attnum = x.n \
                where k.contype in ('p', 'u') order by k.contype = 'p'";
    for row in rows(conn, keys, &[])? {
        let get = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
        let Some(&at) = by_oid.get(&get(0)) else { continue };
        if let Some(column) = relations[at].columns.iter_mut().find(|c| c.word.name == get(1)) {
            // Primary keys come last: they win over a unique constraint
            if get(2) == "true" || column.key.is_none() {
                column.key = Some(if get(2) == "true" { Key::Primary } else { Key::Unique });
                column.key_position = get(3).parse().ok();
            }
        }
    }

    let references_sql = "select k.conname, k.conrelid, k.confrelid, \
                array(select a.attname from unnest(k.conkey) with ordinality x(n, i) \
                      join pg_attribute a on a.attrelid = k.conrelid and a.attnum = x.n order by x.i), \
                array(select a.attname from unnest(k.confkey) with ordinality x(n, i) \
                      join pg_attribute a on a.attrelid = k.confrelid and a.attnum = x.n order by x.i) \
         from pg_constraint k where k.contype = 'f'";
    let mut references = Vec::new();
    for row in conn.query(references_sql, vec![])?.rows {
        let text = |i: usize| row.get(i).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let oid = |i: usize| row.get(i).and_then(|v| v.as_i64()).map(|o| o.to_string()).unwrap_or_default();
        let list = |i: usize| array(row.get(i));
        let (Some(&from), Some(&to)) = (by_oid.get(&oid(1)), by_oid.get(&oid(2))) else { continue };
        references.push(Reference {
            name: text(0),
            from: relations[from].word.name.clone(),
            from_columns: list(3),
            to: relations[to].word.name.clone(),
            to_columns: list(4),
        });
    }

    let mut others: Vec<Named> = Vec::new();
    let named = [
        (
            "case p.prokind when 'p' then 'procedure' else 'function' end",
            "pg_proc p join pg_namespace n on n.oid = p.pronamespace",
            "p.prokind in ('f', 'p')",
            "pg_function_is_visible(p.oid), n.nspname, p.proname, quote_ident(n.nspname), quote_ident(p.proname)",
            "quote_ident(n.nspname) || '.' || quote_ident(p.proname) || '(' || oidvectortypes(p.proargtypes) || ')'",
            own("pg_proc", "p.oid"),
        ),
        (
            "'sequence'",
            "pg_class p join pg_namespace n on n.oid = p.relnamespace",
            "p.relkind = 'S'",
            "pg_table_is_visible(p.oid), n.nspname, p.relname, quote_ident(n.nspname), quote_ident(p.relname)",
            "quote_ident(n.nspname) || '.' || quote_ident(p.relname)",
            own("pg_class", "p.oid"),
        ),
        (
            "case p.typtype when 'd' then 'domain' else 'type' end",
            "pg_type p join pg_namespace n on n.oid = p.typnamespace",
            "(p.typtype in ('d', 'e', 'r') or p.typtype = 'c' and (select relkind from pg_class where oid = p.typrelid) = 'c')",
            "pg_type_is_visible(p.oid), n.nspname, p.typname, quote_ident(n.nspname), quote_ident(p.typname)",
            "quote_ident(n.nspname) || '.' || quote_ident(p.typname)",
            own("pg_type", "p.oid"),
        ),
    ];
    for (kind, from, filter, words, object, own) in named {
        let sql = format!(
            "select {kind}, {words}, {object} from {from} where {filter} and {USER_SCHEMA} and {own} order by 3, 4, 7"
        );
        for row in rows(conn, &sql, &[])? {
            let kind = match row.first().cloned().flatten().as_deref() {
                Some("procedure") => ObjectKind::Procedure,
                Some("function") => ObjectKind::Function,
                Some("sequence") => ObjectKind::Sequence,
                Some("domain") => ObjectKind::Domain,
                _ => ObjectKind::Type,
            };
            let word = word(&row, 1);
            // An overloaded routine is one name to complete; it opens its first
            if others.last().is_some_and(|o: &Named| o.word.name == word.name && o.kind == kind) {
                continue;
            }
            others.push(Named { word, kind, object: row.get(6).cloned().flatten() });
        }
    }
    relations.sort_by(|a, b| a.word.name.cmp(&b.word.name));
    Ok(Catalog { relations, others, references })
}

/// A text array's elements
fn array(value: Option<&db_types::Value>) -> Vec<String> {
    let Some(text) = value.and_then(|v| v.as_str()) else { return Vec::new() };
    let inner = text.trim_start_matches('{').trim_end_matches('}');
    if inner.is_empty() {
        return Vec::new();
    }
    inner.split(',').map(|s| s.trim_matches('"').replace("\\\"", "\"")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fixture;

    #[test]
    fn names_are_what_a_statement_calls_them() {
        let Some(conn) = fixture() else { return };
        let catalog = catalog(&conn).unwrap();
        let relation = |name: &str| catalog.relations.iter().find(|r| r.word.name == name);
        // public is on the search_path; sales is not
        let tipos = relation("tipos").expect("public.tipos, bare");
        assert_eq!(tipos.schema.as_deref(), Some("public"));
        assert_eq!(tipos.columns[0].key, Some(Key::Primary));
        let order = relation("sales.order").expect("sales.order");
        assert_eq!(order.word.sql, "sales.\"order\"");
        assert_eq!(tipos.object.as_deref(), Some("public.tipos"));
        assert_eq!(
            order.columns.iter().map(|c| c.word.name.as_str()).take(2).collect::<Vec<_>>(),
            ["id", "customer_id"]
        );
        let item = relation("sales.order_item").unwrap();
        assert_eq!(item.columns.iter().filter_map(|c| c.key_position).collect::<Vec<_>>(), [0, 1]);
        let odd = relation("Mixed Case.Odd Table").unwrap();
        assert_eq!(odd.word.sql, "\"Mixed Case\".\"Odd Table\"");
        assert_eq!(odd.columns[1].word.sql, "\"select\"");
        assert_eq!(relation("sales.open_orders").unwrap().kind, RelationKind::View);

        let fk = catalog.references.iter().find(|r| r.from == "sales.order").unwrap();
        assert_eq!(
            (fk.to.as_str(), fk.from_columns.clone(), fk.to_columns.clone()),
            ("sales.customer", vec!["customer_id".into()], vec!["id".into()])
        );

        let total = catalog.others.iter().filter(|o| o.word.name == "sales.order_total").collect::<Vec<_>>();
        assert_eq!(total.len(), 1, "one name for its overloads");
        assert_eq!(total[0].object.as_deref(), Some("sales.order_total(bigint)"));
        assert!(catalog.others.iter().any(|o| o.kind == ObjectKind::Type && o.word.name == "sales.status"));
        // citext's are the extension's
        assert!(!catalog.others.iter().any(|o| o.word.name.contains("citext")));
    }
}
