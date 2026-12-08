//! The SQL that creates an object again. The server writes most of it
//! (`pg_get_viewdef`, `pg_get_functiondef`, `pg_get_constraintdef`,
//! `pg_get_indexdef`, `pg_get_triggerdef`); a table, a sequence, a type and
//! a domain are put together here from the catalog.

use db_types::ObjectKind;
use pg_core::{Connection, Error, Result};

use crate::table::{columns, refs, target, triggers};
use crate::{one, rows, split_name};

/// The script that creates `name` again, its comments included
pub fn script(conn: &Connection, kind: ObjectKind, name: &str) -> Result<String> {
    let mut out = match kind {
        ObjectKind::Table => table(conn, name)?,
        ObjectKind::View => {
            let def = single(conn, "select pg_get_viewdef($1::regclass, true)", name)?;
            format!("CREATE OR REPLACE VIEW {name} AS\n{}\n", def.trim_end())
        }
        ObjectKind::MaterializedView => {
            let def = single(conn, "select pg_get_viewdef($1::regclass, true)", name)?;
            let mut out =
                format!("CREATE MATERIALIZED VIEW {name} AS\n{}\nWITH DATA;\n", def.trim_end().trim_end_matches(';'));
            out.push_str(&indexes(conn, name)?);
            out
        }
        ObjectKind::Function | ObjectKind::Procedure => {
            format!("{};\n", single(conn, "select pg_get_functiondef($1::regprocedure)", name)?.trim_end())
        }
        ObjectKind::Trigger => {
            let (_, oid, params) = target(kind, name)?;
            let sql = format!("select pg_get_triggerdef({oid}, true)");
            let def = one(rows(conn, &sql, &refs(&params))?, name)?.into_iter().next().flatten().unwrap_or_default();
            format!("{def};\n")
        }
        ObjectKind::Index => format!("{};\n", single(conn, "select pg_get_indexdef($1::regclass)", name)?),
        ObjectKind::Sequence => sequence(conn, name)?,
        ObjectKind::Type => user_type(conn, name)?,
        ObjectKind::Domain => domain(conn, name)?,
        ObjectKind::Schema => {
            let bare = split_name(name).join(".");
            let owner = single(conn, "select pg_get_userbyid(nspowner) from pg_namespace where nspname = $1", &bare)?;
            format!("CREATE SCHEMA {name} AUTHORIZATION {};\n", quote(conn, &owner)?)
        }
        ObjectKind::Extension => {
            let bare = split_name(name).join(".");
            let row = one(
                rows(
                    conn,
                    "select quote_ident(extnamespace::regnamespace::text), quote_literal(extversion) \
                     from pg_extension where extname = $1",
                    &[&bare],
                )?,
                name,
            )?;
            let at = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
            format!("CREATE EXTENSION IF NOT EXISTS {name} WITH SCHEMA {} VERSION {};\n", at(0), at(1))
        }
        ObjectKind::Role => role(conn, name)?,
        _ => return Err(Error::Client { message: format!("{name} is not an object PostgreSQL has.") }),
    };
    out.push_str(&comments(conn, kind, name)?);
    Ok(out)
}

/// The one value a query about `name` returns
fn single(conn: &Connection, sql: &str, name: &str) -> Result<String> {
    Ok(one(rows(conn, sql, &[name])?, name)?.into_iter().next().flatten().unwrap_or_default())
}

fn quote(conn: &Connection, name: &str) -> Result<String> {
    single(conn, "select quote_ident($1)", name)
}

fn table(conn: &Connection, name: &str) -> Result<String> {
    let mut lines: Vec<String> = columns(conn, name)?
        .into_iter()
        .map(|c| {
            let mut line = format!("    {} {}", quote_name(&c.name), c.type_name);
            if let Some(collation) = &c.collation {
                line.push_str(&format!(" COLLATE {collation}"));
            }
            if let Some(identity) = c.identity {
                line.push_str(&format!(" GENERATED {identity} AS IDENTITY"));
            } else if let Some(expression) = &c.generated {
                line.push_str(&format!(" GENERATED ALWAYS AS ({expression}) STORED"));
            } else if let Some(default) = &c.default {
                line.push_str(&format!(" DEFAULT {default}"));
            }
            if c.not_null {
                line.push_str(" NOT NULL");
            }
            line
        })
        .collect();
    let constraints = rows(
        conn,
        "select quote_ident(conname), pg_get_constraintdef(oid, true) from pg_constraint \
         where conrelid = $1::regclass and contype in ('p', 'u', 'c', 'x', 'f') \
         order by position(contype in 'pucxf'), conname",
        &[name],
    )?;
    for c in constraints {
        let at = |i: usize| c.get(i).cloned().flatten().unwrap_or_default();
        lines.push(format!("    CONSTRAINT {} {}", at(0), at(1)));
    }
    let partition = single(conn, "select pg_get_partkeydef($1::regclass)", name)?;
    let mut out = format!("CREATE TABLE {name} (\n{}\n)", lines.join(",\n"));
    if !partition.is_empty() {
        out.push_str(&format!(" PARTITION BY {partition}"));
    }
    out.push_str(";\n");
    out.push_str(&indexes(conn, name)?);
    let mut first = true;
    for trigger in triggers(conn, name)? {
        let (_, oid, params) = target(ObjectKind::Trigger, &trigger.name)?;
        let sql = format!("select pg_get_triggerdef({oid}, true)");
        if let Some(def) = one(rows(conn, &sql, &refs(&params))?, &trigger.name)?.into_iter().next().flatten() {
            if std::mem::take(&mut first) {
                out.push('\n');
            }
            out.push_str(&format!("{def};\n"));
        }
    }
    Ok(out)
}

/// A name of the catalog's, quoted where SQL needs it. Lower case letters,
/// digits and `_` read back bare unless they are a keyword, which the
/// server knows better: what is not plain is quoted here, the rest asked.
pub(crate) fn quote_name(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if plain && !RESERVED.contains(&name) {
        name.to_string()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

/// PostgreSQL's reserved words, which a column name must be quoted to be
const RESERVED: &[&str] = &[
    "all",
    "analyse",
    "analyze",
    "and",
    "any",
    "array",
    "as",
    "asc",
    "asymmetric",
    "authorization",
    "binary",
    "both",
    "case",
    "cast",
    "check",
    "collate",
    "collation",
    "column",
    "concurrently",
    "constraint",
    "create",
    "cross",
    "current_catalog",
    "current_date",
    "current_role",
    "current_schema",
    "current_time",
    "current_timestamp",
    "current_user",
    "default",
    "deferrable",
    "desc",
    "distinct",
    "do",
    "else",
    "end",
    "except",
    "false",
    "fetch",
    "for",
    "foreign",
    "freeze",
    "from",
    "full",
    "grant",
    "group",
    "having",
    "ilike",
    "in",
    "initially",
    "inner",
    "intersect",
    "into",
    "is",
    "isnull",
    "join",
    "lateral",
    "leading",
    "left",
    "like",
    "limit",
    "localtime",
    "localtimestamp",
    "natural",
    "not",
    "notnull",
    "null",
    "offset",
    "on",
    "only",
    "or",
    "order",
    "outer",
    "overlaps",
    "placing",
    "primary",
    "references",
    "returning",
    "right",
    "select",
    "session_user",
    "similar",
    "some",
    "symmetric",
    "system_user",
    "table",
    "tablesample",
    "then",
    "to",
    "trailing",
    "true",
    "union",
    "unique",
    "user",
    "using",
    "variadic",
    "verbose",
    "when",
    "where",
    "window",
    "with",
];

/// The indexes no constraint makes, each a statement
fn indexes(conn: &Connection, relation: &str) -> Result<String> {
    let found = rows(
        conn,
        "select pg_get_indexdef(i.indexrelid) from pg_index i where i.indrelid = $1::regclass \
         and not exists (select 1 from pg_constraint c where c.conindid = i.indexrelid and c.conrelid = i.indrelid) \
         order by (select relname from pg_class where oid = i.indexrelid)",
        &[relation],
    )?;
    let defs: Vec<String> = found.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect();
    Ok(if defs.is_empty() { String::new() } else { format!("\n{};\n", defs.join(";\n")) })
}

fn sequence(conn: &Connection, name: &str) -> Result<String> {
    let row = one(
        rows(
            conn,
            "select format_type(seqtypid, null), seqincrement, seqmin, seqmax, seqstart, seqcache, seqcycle \
             from pg_sequence where seqrelid = $1::regclass",
            &[name],
        )?,
        name,
    )?;
    let at = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
    let cycle = if at(6) == "true" { "\n    CYCLE" } else { "" };
    Ok(format!(
        "CREATE SEQUENCE {name}\n    AS {}\n    INCREMENT BY {}\n    MINVALUE {}\n    MAXVALUE {}\n    START WITH {}\n    CACHE {}{cycle};\n",
        at(0),
        at(1),
        at(2),
        at(3),
        at(4),
        at(5)
    ))
}

fn user_type(conn: &Connection, name: &str) -> Result<String> {
    let row = one(
        rows(
            conn,
            "select t.typtype, \
                    (select string_agg(quote_literal(e.enumlabel), ', ' order by e.enumsortorder) \
                     from pg_enum e where e.enumtypid = t.oid), \
                    (select string_agg('    ' || quote_ident(a.attname) || ' ' || format_type(a.atttypid, a.atttypmod), \
                     E',\\n' order by a.attnum) from pg_attribute a where a.attrelid = t.typrelid and a.attnum > 0 \
                     and not a.attisdropped), \
                    (select format_type(r.rngsubtype, null) from pg_range r where r.rngtypid = t.oid) \
             from pg_type t where t.oid = $1::regtype",
            &[name],
        )?,
        name,
    )?;
    let at = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
    Ok(match at(0).as_str() {
        "e" => format!("CREATE TYPE {name} AS ENUM ({});\n", at(1)),
        "c" => format!("CREATE TYPE {name} AS (\n{}\n);\n", at(2)),
        "r" => format!("CREATE TYPE {name} AS RANGE (SUBTYPE = {});\n", at(3)),
        _ => return Err(Error::Client { message: format!("{name} is not an enum, a composite or a range.") }),
    })
}

fn domain(conn: &Connection, name: &str) -> Result<String> {
    let row = one(
        rows(
            conn,
            "select format_type(t.typbasetype, t.typtypmod), t.typdefault, t.typnotnull, \
                    (select string_agg(E'\\n    CONSTRAINT ' || quote_ident(c.conname) || ' ' || pg_get_constraintdef(c.oid, true), \
                     '' order by c.conname) from pg_constraint c where c.contypid = t.oid and c.contype = 'c') \
             from pg_type t where t.oid = $1::regtype",
            &[name],
        )?,
        name,
    )?;
    let at = |i: usize| row.get(i).cloned().flatten();
    let mut out = format!("CREATE DOMAIN {name} AS {}", at(0).unwrap_or_default());
    if let Some(default) = at(1) {
        out.push_str(&format!("\n    DEFAULT {default}"));
    }
    if at(2).as_deref() == Some("true") {
        out.push_str("\n    NOT NULL");
    }
    out.push_str(&at(3).unwrap_or_default());
    out.push_str(";\n");
    Ok(out)
}

fn role(conn: &Connection, name: &str) -> Result<String> {
    let bare = split_name(name).join(".");
    let row = one(
        rows(
            conn,
            "select rolcanlogin, rolsuper, rolcreatedb, rolcreaterole, rolinherit, rolreplication, rolconnlimit \
             from pg_roles where rolname = $1",
            &[&bare],
        )?,
        name,
    )?;
    let flag = |i: usize, yes: &str, no: &str| {
        if row.get(i).cloned().flatten().as_deref() == Some("true") { yes } else { no }.to_string()
    };
    let mut options = vec![
        flag(0, "LOGIN", "NOLOGIN"),
        flag(1, "SUPERUSER", "NOSUPERUSER"),
        flag(2, "CREATEDB", "NOCREATEDB"),
        flag(3, "CREATEROLE", "NOCREATEROLE"),
        flag(4, "INHERIT", "NOINHERIT"),
        flag(5, "REPLICATION", "NOREPLICATION"),
    ];
    if let Some(limit) = row.get(6).cloned().flatten().filter(|l| l != "-1") {
        options.push(format!("CONNECTION LIMIT {limit}"));
    }
    Ok(format!("CREATE ROLE {name} WITH {};\n", options.join(" ")))
}

/// The object's COMMENT ON statements: its own, and its columns' for a
/// relation
fn comments(conn: &Connection, kind: ObjectKind, name: &str) -> Result<String> {
    let keyword = match kind {
        ObjectKind::Table => "TABLE",
        ObjectKind::View => "VIEW",
        ObjectKind::MaterializedView => "MATERIALIZED VIEW",
        ObjectKind::Function => "FUNCTION",
        ObjectKind::Procedure => "PROCEDURE",
        ObjectKind::Sequence => "SEQUENCE",
        ObjectKind::Type => "TYPE",
        ObjectKind::Domain => "DOMAIN",
        ObjectKind::Index => "INDEX",
        ObjectKind::Schema => "SCHEMA",
        ObjectKind::Extension => "EXTENSION",
        ObjectKind::Role => "ROLE",
        _ => return Ok(String::new()),
    };
    let mut out = String::new();
    if let Some(text) = crate::table::description(conn, kind, name)? {
        let literal = single(conn, "select quote_literal($1)", &text)?;
        out.push_str(&format!("\nCOMMENT ON {keyword} {name} IS {literal};\n"));
    }
    if matches!(kind, ObjectKind::Table | ObjectKind::View | ObjectKind::MaterializedView) {
        let found = rows(
            conn,
            "select quote_ident(a.attname), quote_literal(col_description(a.attrelid, a.attnum)) from pg_attribute a \
             where a.attrelid = $1::regclass and a.attnum > 0 and not a.attisdropped \
             and col_description(a.attrelid, a.attnum) is not null order by a.attnum",
            &[name],
        )?;
        for r in found {
            let at = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
            out.push_str(&format!("COMMENT ON COLUMN {name}.{} IS {};\n", at(0), at(1)));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fixture;

    #[test]
    fn column_names_are_quoted_where_sql_needs_it() {
        assert_eq!(quote_name("total"), "total");
        assert_eq!(quote_name("select"), "\"select\"");
        assert_eq!(quote_name("Id"), "\"Id\"");
        assert_eq!(quote_name("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn every_kind_of_the_fixture_has_its_ddl() {
        let Some(conn) = fixture() else { return };
        let ddl = |kind, name: &str| script(&conn, kind, name).unwrap();
        let order = ddl(ObjectKind::Table, "sales.\"order\"");
        assert!(order.starts_with("CREATE TABLE sales.\"order\" (\n    id bigint DEFAULT nextval("), "{order}");
        assert!(order.contains("total_net numeric GENERATED ALWAYS AS ("), "{order}");
        assert!(order.contains("CONSTRAINT order_pkey PRIMARY KEY (id)"), "{order}");
        assert!(
            order.contains("CREATE INDEX order_open ON sales.\"order\" USING btree (customer_id) WHERE"),
            "{order}"
        );
        assert!(
            order.contains("CREATE TRIGGER order_touch BEFORE INSERT OR UPDATE OF total ON sales.\"order\""),
            "{order}"
        );
        assert!(order.contains("COMMENT ON COLUMN sales.\"order\".total IS 'Before the discount';"), "{order}");
        assert!(ddl(ObjectKind::Table, "sales.customer").contains("id integer GENERATED ALWAYS AS IDENTITY NOT NULL"));
        assert!(ddl(ObjectKind::Table, "\"Mixed Case\".\"Odd Table\"").contains("    \"select\" text"));
        assert!(ddl(ObjectKind::View, "sales.open_orders")
            .starts_with("CREATE OR REPLACE VIEW sales.open_orders AS\n SELECT"));
        let totals = ddl(ObjectKind::MaterializedView, "sales.totals_by_customer");
        assert!(totals.contains("WITH DATA;\n\nCREATE UNIQUE INDEX totals_by_customer_id"), "{totals}");
        assert!(ddl(ObjectKind::Function, "sales.order_total(bigint)").contains("BEGIN ATOMIC"));
        assert!(ddl(ObjectKind::Procedure, "sales.cancel_order(bigint, boolean)")
            .starts_with("CREATE OR REPLACE PROCEDURE"));
        assert!(ddl(ObjectKind::Trigger, "sales.\"order\".order_touch").starts_with("CREATE TRIGGER order_touch"));
        assert!(ddl(ObjectKind::Sequence, "sales.order_number").contains("INCREMENT BY 10"));
        assert_eq!(
            ddl(ObjectKind::Type, "sales.status"),
            "CREATE TYPE sales.status AS ENUM ('open', 'paid', 'cancelled');\n"
        );
        assert!(ddl(ObjectKind::Type, "sales.address").contains("    zip character varying(9)\n);"));
        let domain = ddl(ObjectKind::Domain, "sales.money_value");
        assert!(
            domain.starts_with("CREATE DOMAIN sales.money_value AS numeric(18,4)\n    DEFAULT 0\n    NOT NULL"),
            "{domain}"
        );
        assert!(domain.contains("COMMENT ON DOMAIN sales.money_value IS 'Never negative';"), "{domain}");
        assert!(ddl(ObjectKind::Schema, "sales").starts_with("CREATE SCHEMA sales AUTHORIZATION "));
        assert!(ddl(ObjectKind::Extension, "citext")
            .starts_with("CREATE EXTENSION IF NOT EXISTS citext WITH SCHEMA public"));
        assert!(ddl(ObjectKind::Index, "sales.customer_name_lower").starts_with("CREATE INDEX customer_name_lower"));
    }
}
