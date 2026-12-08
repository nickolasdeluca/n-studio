//! A table's rows changed from a grid: the statements that make the
//! changes. A row is told from the others by its key; a value is written as
//! a string literal, which the server reads as the column's type, and what
//! it cannot read is the server's to say.

use db_types::rows::{Assign, RowChanges, RowEditing};
use pg_core::{Connection, Error, Result};

use crate::ddl::quote_name;
use crate::rows;

/// A table's column, as a change writes to it
#[derive(Debug, Clone)]
struct Column {
    name: String,
    not_null: bool,
    /// `GENERATED ALWAYS` as identity, or a generated column: the server
    /// gives its value
    generated: bool,
    /// Its type's category, through a domain: `N` numeric, `S` string, `B`
    /// boolean…
    category: String,
    /// `real` and `double precision`: an equality on them may miss the row
    approximate: bool,
}

/// The table `name` names, as its catalog has it, with its columns and its
/// keys (primary first, then unique; each as its columns in order). `None`
/// for what is not a table.
struct Table {
    name: String,
    columns: Vec<Column>,
    keys: Vec<(bool, Vec<String>)>,
}

fn table(conn: &Connection, name: &str) -> Result<Option<Table>> {
    let found = rows(
        conn,
        "select quote_ident(n.nspname) || '.' || quote_ident(c.relname) from pg_class c \
         join pg_namespace n on n.oid = c.relnamespace where c.oid = $1::regclass and c.relkind in ('r', 'p')",
        &[name],
    )?;
    let Some(Some(canonical)) = found.into_iter().next().and_then(|r| r.into_iter().next()) else {
        return Ok(None);
    };
    let columns = rows(
        conn,
        "select a.attname, a.attnotnull, a.attidentity = 'a' or a.attgenerated <> '', \
                (select b.typcategory from pg_type b where b.oid = coalesce(nullif(t.typbasetype, 0), t.oid)), \
                coalesce(nullif(t.typbasetype, 0), t.oid) in ('real'::regtype, 'double precision'::regtype) \
         from pg_attribute a join pg_type t on t.oid = a.atttypid \
         where a.attrelid = $1::regclass and a.attnum > 0 and not a.attisdropped order by a.attnum",
        &[&canonical],
    )?
    .into_iter()
    .map(|r| {
        let at = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
        Column {
            name: at(0),
            not_null: at(1) == "true",
            generated: at(2) == "true",
            category: at(3),
            approximate: at(4) == "true",
        }
    })
    .collect();
    let mut keys: Vec<(String, bool, Vec<String>)> = Vec::new();
    for r in rows(
        conn,
        "select k.oid, k.contype = 'p', a.attname from pg_constraint k \
         cross join lateral unnest(k.conkey) with ordinality u(attnum, place) \
         join pg_attribute a on a.attrelid = k.conrelid and a.attnum = u.attnum \
         where k.conrelid = $1::regclass and k.contype in ('p', 'u') \
         order by k.contype, k.oid, u.place",
        &[&canonical],
    )? {
        let at = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
        match keys.last_mut() {
            Some((oid, _, columns)) if *oid == at(0) => columns.push(at(2)),
            _ => keys.push((at(0), at(1) == "true", vec![at(2)])),
        }
    }
    let keys = keys.into_iter().map(|(_, primary, columns)| (primary, columns)).collect();
    Ok(Some(Table { name: canonical, columns, keys }))
}

impl Table {
    fn column(&self, name: &str) -> Result<&Column> {
        self.columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| invalid(format!("{} has no column {name}.", self.name)))
    }

    /// The primary key, else a unique key without nulls; on columns an
    /// equality finds a row by
    fn editing(&self) -> Option<RowEditing> {
        let identifies = |columns: &[String], nulls: bool| {
            columns
                .iter()
                .all(|name| self.columns.iter().any(|c| &c.name == name && !c.approximate && (nulls || c.not_null)))
        };
        let key = self
            .keys
            .iter()
            .find(|(primary, columns)| *primary && identifies(columns, true))
            .or_else(|| self.keys.iter().find(|(primary, columns)| !*primary && identifies(columns, false)))?;
        let editable = self.columns.iter().filter(|c| !c.generated).map(|c| c.name.clone()).collect();
        Some(RowEditing { key: key.1.clone(), editable })
    }
}

fn invalid(message: String) -> Error {
    Error::Client { message }
}

/// How a table's rows can be changed; `None` for what is not a table, or a
/// table nothing tells one row of from another
pub fn editing(conn: &Connection, table_name: &str) -> Result<Option<RowEditing>> {
    Ok(table(conn, table_name)?.and_then(|t| t.editing()))
}

/// A value as SQL writes it: NULL, or a literal the server reads as the
/// column's type. An empty value of a type that is not text is NULL, and a
/// number typed with a decimal comma takes a point.
fn written(column: &Column, value: Option<&str>) -> String {
    let Some(value) = value else { return "NULL".into() };
    let trimmed = value.trim();
    let text = column.category == "S";
    if trimmed.is_empty() && !text {
        return "NULL".into();
    }
    let value = if column.category == "N" && trimmed.matches(',').count() == 1 && !trimmed.contains('.') {
        trimmed.replace(',', ".")
    } else if text {
        value.to_string()
    } else {
        trimmed.to_string()
    };
    format!("'{}'", value.replace('\'', "''"))
}

/// The statements that make a grid's changes the table's: deletes, then
/// updates, then inserts
pub fn statements(conn: &Connection, table_name: &str, changes: &RowChanges) -> Result<Vec<String>> {
    let table = table(conn, table_name)?.ok_or_else(|| invalid(format!("{table_name} is not a table.")))?;
    let editing = table.editing().ok_or_else(|| {
        invalid(format!("{} has no key that tells its rows apart: they cannot be changed here.", table.name))
    })?;
    let assignments = |set: &[Assign]| -> Result<Vec<(String, String)>> {
        set.iter()
            .map(|a| {
                if !editing.editable.contains(&a.column) {
                    return Err(invalid(format!("The column {} cannot be given a value.", a.column)));
                }
                Ok((quote_name(&a.column), written(table.column(&a.column)?, a.value.as_deref())))
            })
            .collect()
    };
    let row = |key: &[Option<String>]| -> Result<String> {
        if key.len() != editing.key.len() {
            return Err(invalid("A row's key does not match the table's.".into()));
        }
        let mut conditions = Vec::new();
        for (name, value) in editing.key.iter().zip(key) {
            let column = table.column(name)?;
            conditions.push(match value {
                None => format!("{} IS NULL", quote_name(name)),
                Some(value) => format!("{} = {}", quote_name(name), written(column, Some(value))),
            });
        }
        Ok(format!("WHERE {}", conditions.join(" AND ")))
    };
    let name = &table.name;
    let mut out = Vec::new();
    for key in &changes.deletes {
        out.push(format!("DELETE FROM {name} {};", row(key)?));
    }
    for update in &changes.updates {
        let set: Vec<String> = assignments(&update.set)?.into_iter().map(|(c, v)| format!("{c} = {v}")).collect();
        if !set.is_empty() {
            out.push(format!("UPDATE {name} SET {} {};", set.join(", "), row(&update.key)?));
        }
    }
    for insert in &changes.inserts {
        let (columns, values): (Vec<String>, Vec<String>) = assignments(insert)?.into_iter().unzip();
        out.push(if columns.is_empty() {
            format!("INSERT INTO {name} DEFAULT VALUES;")
        } else {
            format!("INSERT INTO {name} ({}) VALUES ({});", columns.join(", "), values.join(", "))
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fixture;
    use db_types::rows::RowUpdate;

    fn set(column: &str, value: Option<&str>) -> Assign {
        Assign { column: column.into(), value: value.map(String::from) }
    }

    #[test]
    fn a_table_is_edited_by_its_key_and_a_view_not_at_all() {
        let Some(conn) = fixture() else { return };
        let tipos = editing(&conn, "public.tipos").unwrap().unwrap();
        assert_eq!(tipos.key, ["id"]);
        let order = editing(&conn, "sales.\"order\"").unwrap().unwrap();
        assert_eq!(order.key, ["id"]);
        assert!(!order.editable.contains(&"total_net".to_string()), "a generated column");
        // An identity GENERATED ALWAYS takes no value; its table's key is
        // still the key
        let customer = editing(&conn, "sales.customer").unwrap().unwrap();
        assert!(!customer.editable.contains(&"id".to_string()));
        assert_eq!(editing(&conn, "sales.order_item").unwrap().unwrap().key, ["order_id", "line"]);
        assert_eq!(editing(&conn, "sales.open_orders").unwrap(), None);
        assert_eq!(editing(&conn, "\"Mixed Case\".\"Odd Table\"").unwrap().unwrap().key, ["Id"]);
    }

    #[test]
    fn changes_become_statements_the_server_takes() {
        let Some(conn) = fixture() else { return };
        let changes = RowChanges {
            updates: vec![RowUpdate {
                key: vec![Some("1".into())],
                set: vec![set("c_numeric", Some("12,5")), set("c_text", Some("it's")), set("c_bool", Some(""))],
            }],
            deletes: vec![vec![Some("2".into())]],
            inserts: vec![vec![set("id", Some("3"))]],
        };
        let sql = statements(&conn, "tipos", &changes).unwrap();
        assert_eq!(
            sql,
            [
                "DELETE FROM public.tipos WHERE id = '2';",
                "UPDATE public.tipos SET c_numeric = '12.5', c_text = 'it''s', c_bool = NULL WHERE id = '1';",
                "INSERT INTO public.tipos (id) VALUES ('3');",
            ]
        );
        let odd = RowChanges {
            updates: vec![RowUpdate { key: vec![Some("1".into())], set: vec![set("select", Some("x"))] }],
            ..RowChanges::default()
        };
        assert_eq!(
            statements(&conn, "\"Mixed Case\".\"Odd Table\"", &odd).unwrap(),
            ["UPDATE \"Mixed Case\".\"Odd Table\" SET \"select\" = 'x' WHERE \"Id\" = '1';"]
        );
        // Each one as the server reads it, without running it
        for statement in sql {
            conn.query(&format!("explain {}", statement.trim_end_matches(';')), vec![]).unwrap();
        }
        assert!(statements(&conn, "sales.open_orders", &RowChanges::default()).is_err());
    }
}
