//! The explorer's tree: schemas, what each holds by kind, and the objects
//! of a kind.

use db_types::{DbObject, ObjectKind};
use pg_core::{Connection, Error, Result};
use serde::Serialize;

use crate::rows;

/// The schemas the user made, `public` among them: not the catalog's
pub(crate) const USER_SCHEMA: &str = "n.nspname !~ '^pg_' and n.nspname <> 'information_schema'";

/// Made by the user: not installed by an extension, nor made by the server
/// along with something else (a range type's constructors). `class` is the
/// catalog the object is in.
pub(crate) fn own(class: &str, oid: &str) -> String {
    format!(
        "not exists (select 1 from pg_depend e where e.classid = '{class}'::regclass and e.objid = {oid} \
         and e.deptype in ('e', 'i'))"
    )
}

/// Where a kind's objects are: the catalog, its row's alias, the filter,
/// the name as the server takes it and as a schema shows it
struct Source {
    from: String,
    filter: String,
    name: &'static str,
    label: &'static str,
    description: &'static str,
}

fn source(kind: ObjectKind) -> Option<Source> {
    const RELATION: &str = "quote_ident(n.nspname) || '.' || quote_ident(o.relname)";
    const ROUTINE: &str =
        "quote_ident(n.nspname) || '.' || quote_ident(o.proname) || '(' || oidvectortypes(o.proargtypes) || ')'";
    const TYPE: &str = "quote_ident(n.nspname) || '.' || quote_ident(o.typname)";
    let relation = |kinds: &str| Source {
        from: "pg_class o join pg_namespace n on n.oid = o.relnamespace".into(),
        filter: format!("o.relkind in ({kinds}) and not o.relispartition and {}", own("pg_class", "o.oid")),
        name: RELATION,
        label: "o.relname",
        description: "obj_description(o.oid, 'pg_class')",
    };
    let routine = |kind: &str| Source {
        from: "pg_proc o join pg_namespace n on n.oid = o.pronamespace".into(),
        filter: format!("o.prokind = '{kind}' and {}", own("pg_proc", "o.oid")),
        name: ROUTINE,
        label: "o.proname || '(' || oidvectortypes(o.proargtypes) || ')'",
        description: "obj_description(o.oid, 'pg_proc')",
    };
    let types = |filter: &str| Source {
        from: "pg_type o join pg_namespace n on n.oid = o.typnamespace".into(),
        filter: format!("{filter} and {}", own("pg_type", "o.oid")),
        name: TYPE,
        label: "o.typname",
        description: "obj_description(o.oid, 'pg_type')",
    };
    Some(match kind {
        ObjectKind::Table => relation("'r', 'p'"),
        ObjectKind::View => relation("'v'"),
        ObjectKind::MaterializedView => relation("'m'"),
        // Not the ones identity columns keep to themselves
        ObjectKind::Sequence => {
            let mut s = relation("'S'");
            s.filter.push_str(
                " and not exists (select 1 from pg_depend i where i.classid = 'pg_class'::regclass \
                 and i.objid = o.oid and i.deptype = 'i')",
            );
            s
        }
        ObjectKind::Function => routine("f"),
        ObjectKind::Procedure => routine("p"),
        // Enums, ranges, and composites of their own (not a table's row)
        ObjectKind::Type => types(
            "(o.typtype in ('e', 'r') or (o.typtype = 'c' and \
             (select c.relkind from pg_class c where c.oid = o.typrelid) = 'c'))",
        ),
        ObjectKind::Domain => types("o.typtype = 'd'"),
        _ => return None,
    })
}

/// How many objects of a kind a schema holds; `schema` is `None` for what
/// the database holds beside its schemas
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KindCount {
    pub schema: Option<String>,
    pub kind: ObjectKind,
    pub count: u64,
}

/// The user's schemas, by name
pub fn schemas(conn: &Connection) -> Result<Vec<String>> {
    let sql = format!("select n.nspname from pg_namespace n where {USER_SCHEMA} order by n.nspname = 'public' desc, 1");
    Ok(rows(conn, &sql, &[])?.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect())
}

/// Every schema with the number of objects of each of its kinds, then the
/// database's extensions and roles. One query.
pub fn counts(conn: &Connection) -> Result<Vec<KindCount>> {
    let mut parts: Vec<String> = ObjectKind::POSTGRES
        .iter()
        .enumerate()
        .map(|(i, kind)| {
            let s = source(*kind).expect("every schema kind has a source");
            format!("select {i}, n.nspname, count(*) from {} where {} and {USER_SCHEMA} group by 2", s.from, s.filter)
        })
        .collect();
    let base = ObjectKind::POSTGRES.len();
    parts.push(format!("select {base}, null, count(*) from pg_extension"));
    parts.push(format!("select {}, null, count(*) from pg_roles where rolname !~ '^pg_'", base + 1));
    let found = rows(conn, &parts.join(" union all "), &[])?;

    let mut counts = Vec::new();
    for schema in schemas(conn)? {
        for kind in ObjectKind::POSTGRES {
            counts.push(KindCount { schema: Some(schema.clone()), kind, count: 0 });
        }
    }
    for kind in ObjectKind::POSTGRES_DATABASE {
        counts.push(KindCount { schema: None, kind, count: 0 });
    }
    for row in found {
        let bad = || Error::Client { message: format!("unexpected count row {row:?}") };
        let i: usize = row.first().cloned().flatten().and_then(|i| i.parse().ok()).ok_or_else(bad)?;
        let count: u64 = row.get(2).cloned().flatten().and_then(|n| n.parse().ok()).ok_or_else(bad)?;
        let (schema, kind) = match i.checked_sub(base) {
            None => (row.get(1).cloned().flatten(), ObjectKind::POSTGRES[i]),
            Some(j) => (None, ObjectKind::POSTGRES_DATABASE[j]),
        };
        if let Some(entry) = counts.iter_mut().find(|c| c.schema == schema && c.kind == kind) {
            entry.count = count;
        }
    }
    Ok(counts)
}

/// The objects of a kind: in a schema, or the database's own kinds with
/// `schema` `None`. Ordered by name.
pub fn objects(conn: &Connection, kind: ObjectKind, schema: Option<&str>) -> Result<Vec<DbObject>> {
    let (sql, labelled) = match (kind, schema) {
        (ObjectKind::Extension, _) => (
            "select quote_ident(o.extname), null, obj_description(o.oid, 'pg_extension') \
             from pg_extension o order by 1"
                .to_string(),
            false,
        ),
        (ObjectKind::Role, _) => (
            "select quote_ident(o.rolname), null, shobj_description(o.oid, 'pg_authid') \
             from pg_roles o where o.rolname !~ '^pg_' order by o.rolname"
                .to_string(),
            false,
        ),
        (ObjectKind::Schema, _) => (
            format!(
                "select quote_ident(n.nspname), null, obj_description(n.oid, 'pg_namespace') \
                 from pg_namespace n where {USER_SCHEMA} order by n.nspname"
            ),
            false,
        ),
        (kind, Some(_)) => {
            let Some(s) = source(kind) else { return Ok(Vec::new()) };
            let sql = format!(
                "select {}, {}, left({}, 255) from {} where {} and n.nspname = $1 order by 2",
                s.name, s.label, s.description, s.from, s.filter
            );
            (sql, true)
        }
        (_, None) => return Ok(Vec::new()),
    };
    let params: Vec<&str> = if labelled { vec![schema.unwrap_or_default()] } else { vec![] };
    Ok(rows(conn, &sql, &params)?
        .into_iter()
        .map(|row| {
            let mut row = row.into_iter();
            let name = row.next().flatten().unwrap_or_default();
            let label = row.next().flatten();
            let description = row.next().flatten().filter(|d| !d.trim().is_empty());
            DbObject { name, parent: None, description, label: if labelled { label } else { None } }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fixture;

    #[test]
    fn the_fixture_is_counted_by_schema() {
        let Some(conn) = fixture() else { return };
        let all = counts(&conn).unwrap();
        let count = |schema: Option<&str>, kind| {
            all.iter().find(|c| c.schema.as_deref() == schema && c.kind == kind).map(|c| c.count)
        };
        assert_eq!(schemas(&conn).unwrap()[0], "public");
        assert_eq!(count(Some("sales"), ObjectKind::Table), Some(3));
        assert_eq!(count(Some("sales"), ObjectKind::View), Some(1));
        assert_eq!(count(Some("sales"), ObjectKind::MaterializedView), Some(1));
        assert_eq!(count(Some("sales"), ObjectKind::Function), Some(3));
        assert_eq!(count(Some("sales"), ObjectKind::Procedure), Some(1));
        // The order number, not the identity column's own
        assert_eq!(count(Some("sales"), ObjectKind::Sequence), Some(1));
        assert_eq!(count(Some("sales"), ObjectKind::Type), Some(3));
        assert_eq!(count(Some("sales"), ObjectKind::Domain), Some(1));
        // citext's functions and types are the extension's
        assert_eq!(count(Some("public"), ObjectKind::Function), Some(0));
        assert_eq!(count(Some("public"), ObjectKind::Table), Some(1));
        assert_eq!(count(Some("Mixed Case"), ObjectKind::Table), Some(1));
        assert!(count(None, ObjectKind::Extension) >= Some(2), "plpgsql and citext");
    }

    #[test]
    fn objects_are_named_as_sql_names_them() {
        let Some(conn) = fixture() else { return };
        let names = |kind, schema| -> Vec<(String, Option<String>)> {
            objects(&conn, kind, Some(schema)).unwrap().into_iter().map(|o| (o.name, o.label)).collect()
        };
        assert_eq!(
            names(ObjectKind::Table, "sales"),
            [
                ("sales.customer".to_string(), Some("customer".to_string())),
                ("sales.\"order\"".into(), Some("order".into())),
                ("sales.order_item".into(), Some("order_item".into())),
            ]
        );
        assert_eq!(names(ObjectKind::Table, "Mixed Case")[0].0, "\"Mixed Case\".\"Odd Table\"");
        let functions = names(ObjectKind::Function, "sales");
        assert_eq!(functions[0].0, "sales.order_total(bigint)");
        assert_eq!(functions[1].1.as_deref(), Some("order_total(bigint, boolean)"));
        let view = &objects(&conn, ObjectKind::View, Some("sales")).unwrap()[0];
        assert_eq!(view.description.as_deref(), Some("What is still to be paid"));
        let extensions = objects(&conn, ObjectKind::Extension, None).unwrap();
        assert!(extensions.iter().any(|e| e.name == "citext" && e.label.is_none()));
    }
}
