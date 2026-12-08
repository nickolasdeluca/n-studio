//! What a viewer shows of an object: a relation's columns, constraints,
//! indexes and triggers, a routine's parameters, and the properties of the
//! rest.

use db_types::ObjectKind;
use pg_core::{Connection, Error, Result};

use crate::tree::{own, USER_SCHEMA};
use crate::{one, rows, split_name};

/// The SQL that names an object's row in its catalog, and the parameters it
/// takes: `$1::regclass` and the like, or a lookup by the parts of its name
pub(crate) fn target(kind: ObjectKind, name: &str) -> Result<(&'static str, &'static str, Vec<String>)> {
    let parts = split_name(name);
    let whole = vec![name.to_string()];
    Ok(match kind {
        ObjectKind::Table
        | ObjectKind::View
        | ObjectKind::MaterializedView
        | ObjectKind::Sequence
        | ObjectKind::Index => ("pg_class", "$1::regclass", whole),
        ObjectKind::Function | ObjectKind::Procedure => ("pg_proc", "$1::regprocedure", whole),
        ObjectKind::Type | ObjectKind::Domain => ("pg_type", "$1::regtype", whole),
        ObjectKind::Trigger if parts.len() == 3 => (
            "pg_trigger",
            "(select t.oid from pg_trigger t join pg_class c on c.oid = t.tgrelid \
              join pg_namespace n on n.oid = c.relnamespace \
              where n.nspname = $1 and c.relname = $2 and t.tgname = $3)",
            parts,
        ),
        ObjectKind::Schema => ("pg_namespace", "(select oid from pg_namespace where nspname = $1)", parts),
        ObjectKind::Extension => ("pg_extension", "(select oid from pg_extension where extname = $1)", parts),
        ObjectKind::Role => ("pg_authid", "(select oid from pg_roles where rolname = $1)", parts),
        _ => return Err(Error::Client { message: format!("{name} is not an object PostgreSQL has.") }),
    })
}

/// The parameters of a query about one object, as `&str`s
pub(crate) fn refs(params: &[String]) -> Vec<&str> {
    params.iter().map(String::as_str).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// As it is declared: `numeric(18,4)`, `character varying(100)`
    pub type_name: String,
    pub not_null: bool,
    pub default: Option<String>,
    /// `ALWAYS` or `BY DEFAULT`, for an identity column
    pub identity: Option<&'static str>,
    /// The expression of a generated column
    pub generated: Option<String>,
    /// Where it is not the type's own
    pub collation: Option<String>,
    pub description: Option<String>,
    /// The type, when it is one the user made: a domain, an enum, a
    /// composite or a range, to open
    pub user_type: Option<(ObjectKind, String)>,
    /// In the primary key, in a foreign key
    pub primary: bool,
    pub foreign: bool,
}

const USER_TYPE: &str = "case when t.typtype = 'd' then 'domain' \
     when t.typtype in ('e', 'r') or (t.typtype = 'c' and (select relkind from pg_class where oid = t.typrelid) = 'c') \
     and t.typnamespace <> 'pg_catalog'::regnamespace then 'type' end";

/// A relation's columns, in order
pub fn columns(conn: &Connection, relation: &str) -> Result<Vec<Column>> {
    Ok(column_rows(conn, "a.attrelid = $1::regclass", "a.attnum", relation)?.into_iter().map(|(_, c)| c).collect())
}

/// The columns of tables, views and materialized views whose own name, or
/// their relation's, contains `text` in any case, with the relation each
/// is in. The user's relations only.
pub fn find_columns(conn: &Connection, text: &str) -> Result<Vec<(String, Column)>> {
    let filter = format!(
        "c.relkind in ('r', 'p', 'v', 'm', 'f') and not c.relispartition and {USER_SCHEMA} and {} \
         and (strpos(lower(c.relname), lower($1)) > 0 or strpos(lower(a.attname), lower($1)) > 0)",
        own("pg_class", "c.oid")
    );
    column_rows(conn, &filter, "n.nspname, c.relname, a.attnum", text)
}

/// Columns, each with its relation's name, where `filter` picks them
fn column_rows(conn: &Connection, filter: &str, order: &str, param: &str) -> Result<Vec<(String, Column)>> {
    let sql = format!(
        "select a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull, pg_get_expr(d.adbin, d.adrelid), \
                a.attidentity, a.attgenerated, \
                case when a.attcollation <> t.typcollation then \
                  (select quote_ident(cn.nspname) || '.' || quote_ident(co.collname) from pg_collation co \
                   join pg_namespace cn on cn.oid = co.collnamespace where co.oid = a.attcollation) end, \
                col_description(a.attrelid, a.attnum), {USER_TYPE}, \
                quote_ident(tn.nspname) || '.' || quote_ident(t.typname), \
                exists (select 1 from pg_constraint k where k.conrelid = a.attrelid and k.contype = 'p' \
                        and a.attnum = any (k.conkey)), \
                exists (select 1 from pg_constraint k where k.conrelid = a.attrelid and k.contype = 'f' \
                        and a.attnum = any (k.conkey)), \
                quote_ident(n.nspname) || '.' || quote_ident(c.relname) \
         from pg_attribute a \
         join pg_class c on c.oid = a.attrelid \
         join pg_namespace n on n.oid = c.relnamespace \
         join pg_type t on t.oid = a.atttypid \
         join pg_namespace tn on tn.oid = t.typnamespace \
         left join pg_attrdef d on d.adrelid = a.attrelid and d.adnum = a.attnum \
         where {filter} and a.attnum > 0 and not a.attisdropped \
         order by {order}"
    );
    Ok(rows(conn, &sql, &[param])?
        .into_iter()
        .map(|r| {
            let at = |i: usize| r.get(i).cloned().flatten();
            let yes = |i: usize| at(i).as_deref() == Some("true");
            let generated = at(5).filter(|g| g == "s");
            let expression = at(3);
            let column = Column {
                name: at(0).unwrap_or_default(),
                type_name: at(1).unwrap_or_default(),
                not_null: yes(2),
                default: if generated.is_some() { None } else { expression.clone() },
                identity: match at(4).as_deref() {
                    Some("a") => Some("ALWAYS"),
                    Some("d") => Some("BY DEFAULT"),
                    _ => None,
                },
                generated: generated.and(expression),
                collation: at(6),
                description: at(7),
                user_type: at(8)
                    .zip(at(9))
                    .map(|(kind, name)| (if kind == "domain" { ObjectKind::Domain } else { ObjectKind::Type }, name)),
                primary: yes(10),
                foreign: yes(11),
            };
            (at(12).unwrap_or_default(), column)
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constraint {
    pub name: String,
    /// `PRIMARY KEY`, `FOREIGN KEY`, `UNIQUE`, `CHECK`, `EXCLUDE`
    pub kind: &'static str,
    pub columns: Vec<String>,
    /// The table a foreign key points at, and its columns
    pub references: Option<(String, Vec<String>)>,
    pub on_update: Option<&'static str>,
    pub on_delete: Option<&'static str>,
    /// As the server writes it: `CHECK ((total >= 0))`
    pub definition: String,
}

fn action(code: Option<&str>) -> Option<&'static str> {
    Some(match code? {
        "a" => "NO ACTION",
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => return None,
    })
}

/// A table's constraints, keys first; NOT NULL is the column's
pub fn constraints(conn: &Connection, table: &str) -> Result<Vec<Constraint>> {
    let sql = "select quote_ident(c.conname), c.contype, \
                      array_to_string(array(select quote_ident(a.attname) from unnest(c.conkey) with ordinality k(n, i) \
                        join pg_attribute a on a.attrelid = c.conrelid and a.attnum = k.n order by k.i), ', '), \
                      case when c.confrelid <> 0 then (select quote_ident(n.nspname) || '.' || quote_ident(r.relname) \
                        from pg_class r join pg_namespace n on n.oid = r.relnamespace where r.oid = c.confrelid) end, \
                      array_to_string(array(select quote_ident(a.attname) from unnest(c.confkey) with ordinality k(n, i) \
                        join pg_attribute a on a.attrelid = c.confrelid and a.attnum = k.n order by k.i), ', '), \
                      c.confupdtype, c.confdeltype, pg_get_constraintdef(c.oid, true) \
               from pg_constraint c \
               where c.conrelid = $1::regclass and c.contype in ('p', 'f', 'u', 'c', 'x') \
               order by position(c.contype in 'pufcx'), c.conname";
    Ok(rows(conn, sql, &[table])?
        .into_iter()
        .map(|r| {
            let at = |i: usize| r.get(i).cloned().flatten();
            let list = |i: usize| at(i).filter(|s| !s.is_empty()).map(|s| s.split(", ").map(str::to_string).collect());
            let foreign = at(3);
            Constraint {
                name: at(0).unwrap_or_default(),
                kind: match at(1).as_deref() {
                    Some("p") => "PRIMARY KEY",
                    Some("f") => "FOREIGN KEY",
                    Some("u") => "UNIQUE",
                    Some("c") => "CHECK",
                    _ => "EXCLUDE",
                },
                columns: list(2).unwrap_or_default(),
                references: foreign.clone().map(|table| (table, list(4).unwrap_or_default())),
                on_update: foreign.as_ref().and(action(at(5).as_deref())),
                on_delete: foreign.as_ref().and(action(at(6).as_deref())),
                definition: at(7).unwrap_or_default(),
            }
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    /// With its schema, as the viewer opens it
    pub name: String,
    pub unique: bool,
    pub primary: bool,
    /// Its columns or expressions, as the server writes them
    pub on: String,
    pub method: String,
    /// A partial index's `WHERE`
    pub predicate: Option<String>,
    /// The constraint it is the index of
    pub constraint: Option<String>,
    pub definition: String,
}

const INDEX_COLUMNS: &str = "quote_ident(n.nspname) || '.' || quote_ident(ic.relname), i.indisunique, i.indisprimary, \
     array_to_string(array(select pg_get_indexdef(i.indexrelid, k, true) from generate_series(1, i.indnkeyatts) k), ', '), \
     am.amname, pg_get_expr(i.indpred, i.indrelid, true), \
     (select quote_ident(k.conname) from pg_constraint k where k.conindid = i.indexrelid and k.conrelid = i.indrelid), \
     pg_get_indexdef(i.indexrelid, 0, true), \
     (select quote_ident(tn.nspname) || '.' || quote_ident(t.relname) from pg_class t \
      join pg_namespace tn on tn.oid = t.relnamespace where t.oid = i.indrelid)";

const INDEX_FROM: &str = "from pg_index i join pg_class ic on ic.oid = i.indexrelid \
     join pg_namespace n on n.oid = ic.relnamespace join pg_am am on am.oid = ic.relam";

fn index_of(r: Vec<Option<String>>) -> (Index, String) {
    let at = |i: usize| r.get(i).cloned().flatten();
    let yes = |i: usize| at(i).as_deref() == Some("true");
    let index = Index {
        name: at(0).unwrap_or_default(),
        unique: yes(1),
        primary: yes(2),
        on: at(3).unwrap_or_default(),
        method: at(4).unwrap_or_default(),
        predicate: at(5),
        constraint: at(6),
        definition: at(7).unwrap_or_default(),
    };
    (index, at(8).unwrap_or_default())
}

/// A relation's indexes, the primary key's first
pub fn indexes(conn: &Connection, relation: &str) -> Result<Vec<Index>> {
    let sql = format!(
        "select {INDEX_COLUMNS} {INDEX_FROM} where i.indrelid = $1::regclass order by not i.indisprimary, ic.relname"
    );
    Ok(rows(conn, &sql, &[relation])?.into_iter().map(|r| index_of(r).0).collect())
}

/// One index, and the table it is on
pub fn index(conn: &Connection, name: &str) -> Result<(Index, String)> {
    let sql = format!("select {INDEX_COLUMNS} {INDEX_FROM} where i.indexrelid = $1::regclass");
    Ok(index_of(one(rows(conn, &sql, &[name])?, name)?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    /// `schema.table.trigger`, as the viewer opens it
    pub name: String,
    pub short: String,
    /// `BEFORE`, `AFTER` or `INSTEAD OF`
    pub timing: &'static str,
    /// `INSERT OR UPDATE`
    pub events: String,
    pub for_each_row: bool,
    pub enabled: bool,
    /// The function it runs, as the viewer opens it
    pub function: String,
}

/// A relation's triggers, by name; not the ones the server makes for
/// foreign keys
pub fn triggers(conn: &Connection, relation: &str) -> Result<Vec<Trigger>> {
    let sql = "select quote_ident(n.nspname) || '.' || quote_ident(c.relname) || '.' || quote_ident(t.tgname), \
                      quote_ident(t.tgname), t.tgtype, t.tgenabled <> 'D', \
                      quote_ident(pn.nspname) || '.' || quote_ident(p.proname) || '(' || oidvectortypes(p.proargtypes) || ')' \
               from pg_trigger t join pg_class c on c.oid = t.tgrelid join pg_namespace n on n.oid = c.relnamespace \
               join pg_proc p on p.oid = t.tgfoid join pg_namespace pn on pn.oid = p.pronamespace \
               where t.tgrelid = $1::regclass and not t.tgisinternal order by t.tgname";
    Ok(rows(conn, sql, &[relation])?
        .into_iter()
        .map(|r| {
            let at = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
            let bits: i64 = at(2).parse().unwrap_or(0);
            let events: Vec<&str> = [(4, "INSERT"), (16, "UPDATE"), (8, "DELETE"), (32, "TRUNCATE")]
                .into_iter()
                .filter(|(bit, _)| bits & bit != 0)
                .map(|(_, e)| e)
                .collect();
            Trigger {
                name: at(0),
                short: at(1),
                timing: if bits & 64 != 0 {
                    "INSTEAD OF"
                } else if bits & 2 != 0 {
                    "BEFORE"
                } else {
                    "AFTER"
                },
                events: events.join(" OR "),
                for_each_row: bits & 1 != 0,
                enabled: at(3) == "true",
                function: at(4),
            }
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: Option<String>,
    /// `IN`, `OUT`, `INOUT`, `VARIADIC`, `TABLE`
    pub mode: &'static str,
    pub type_name: String,
}

/// A routine's parameters, in order, and what it returns
pub fn parameters(conn: &Connection, routine: &str) -> Result<(Vec<Parameter>, Option<String>)> {
    let sql = "select n.name, coalesce(m.mode, 'i'), format_type(t.type, null) \
               from pg_proc p \
               cross join lateral unnest(coalesce(p.proallargtypes, p.proargtypes::oid[])) with ordinality t(type, i) \
               left join lateral unnest(p.proargnames) with ordinality n(name, j) on n.j = t.i \
               left join lateral unnest(p.proargmodes) with ordinality m(mode, k) on m.k = t.i \
               where p.oid = $1::regprocedure order by t.i";
    let parameters = rows(conn, sql, &[routine])?
        .into_iter()
        .map(|r| {
            let at = |i: usize| r.get(i).cloned().flatten();
            Parameter {
                name: at(0).filter(|n| !n.is_empty()),
                mode: match at(1).as_deref() {
                    Some("o") => "OUT",
                    Some("b") => "INOUT",
                    Some("v") => "VARIADIC",
                    Some("t") => "TABLE",
                    _ => "IN",
                },
                type_name: at(2).unwrap_or_default(),
            }
        })
        .collect();
    let result = one(
        rows(conn, "select pg_get_function_result(p.oid) from pg_proc p where p.oid = $1::regprocedure", &[routine])?,
        routine,
    )?;
    Ok((parameters, result.into_iter().next().flatten()))
}

/// What a properties tab shows of an object: label and value
pub type Properties = Vec<(&'static str, Option<String>)>;

/// The properties of an object without a grid of its own: a sequence, a
/// type, a domain, an index, a schema, an extension, a role
pub fn properties(conn: &Connection, kind: ObjectKind, name: &str) -> Result<Properties> {
    let (labels, sql): (&[&'static str], &str) = match kind {
        ObjectKind::Sequence => (
            &["Type", "Last value", "Start", "Increment", "Minimum", "Maximum", "Cache", "Cycles", "Owned by"],
            "select format_type(s.seqtypid, null), \
                    (select q.last_value::text from pg_sequences q \
                     where (quote_ident(q.schemaname) || '.' || quote_ident(q.sequencename))::regclass = s.seqrelid), \
                    s.seqstart, s.seqincrement, s.seqmin, s.seqmax, s.seqcache, case when s.seqcycle then 'Yes' else 'No' end, \
                    (select quote_ident(tn.nspname) || '.' || quote_ident(t.relname) || '.' || quote_ident(a.attname) \
                     from pg_depend d join pg_class t on t.oid = d.refobjid join pg_namespace tn on tn.oid = t.relnamespace \
                     join pg_attribute a on a.attrelid = d.refobjid and a.attnum = d.refobjsubid \
                     where d.classid = 'pg_class'::regclass and d.objid = s.seqrelid and d.deptype = 'a' \
                     and d.refclassid = 'pg_class'::regclass) \
             from pg_sequence s where s.seqrelid = $1::regclass",
        ),
        ObjectKind::Type => (
            &["Kind", "Values", "Attributes", "Subtype"],
            "select case t.typtype when 'e' then 'Enum' when 'c' then 'Composite' when 'r' then 'Range' end, \
                    (select string_agg(quote_literal(e.enumlabel), ', ' order by e.enumsortorder) \
                     from pg_enum e where e.enumtypid = t.oid), \
                    (select string_agg(quote_ident(a.attname) || ' ' || format_type(a.atttypid, a.atttypmod), ', ' \
                     order by a.attnum) from pg_attribute a where a.attrelid = t.typrelid and a.attnum > 0 \
                     and not a.attisdropped), \
                    (select format_type(r.rngsubtype, null) from pg_range r where r.rngtypid = t.oid) \
             from pg_type t where t.oid = $1::regtype",
        ),
        ObjectKind::Domain => (
            &["Type", "Not null", "Default", "Check", "Collation"],
            "select format_type(t.typbasetype, t.typtypmod), case when t.typnotnull then 'Yes' else 'No' end, \
                    t.typdefault, \
                    (select string_agg(pg_get_constraintdef(c.oid, true), ' AND ' order by c.conname) \
                     from pg_constraint c where c.contypid = t.oid and c.contype = 'c'), \
                    (select co.collname from pg_collation co where co.oid = t.typcollation and t.typcollation <> \
                     (select b.typcollation from pg_type b where b.oid = t.typbasetype)) \
             from pg_type t where t.oid = $1::regtype",
        ),
        ObjectKind::Index => {
            let (i, table) = index(conn, name)?;
            return Ok(vec![
                ("Table", Some(table)),
                ("On", Some(i.on)),
                ("Unique", Some(yes(i.unique))),
                ("Method", Some(i.method)),
                ("Condition", i.predicate),
                ("Enforces", i.constraint),
            ]);
        }
        ObjectKind::Schema => (
            &["Owner"],
            "select pg_get_userbyid(n.nspowner) from pg_namespace n where n.nspname = $1",
        ),
        ObjectKind::Extension => (
            &["Version", "Schema", "Relocatable"],
            "select e.extversion, e.extnamespace::regnamespace::text, case when e.extrelocatable then 'Yes' else 'No' end \
             from pg_extension e where e.extname = $1",
        ),
        ObjectKind::Role => (
            &["Can log in", "Superuser", "Creates databases", "Creates roles", "Replication", "Connection limit",
              "Valid until", "Member of"],
            "select case when r.rolcanlogin then 'Yes' else 'No' end, case when r.rolsuper then 'Yes' else 'No' end, \
                    case when r.rolcreatedb then 'Yes' else 'No' end, case when r.rolcreaterole then 'Yes' else 'No' end, \
                    case when r.rolreplication then 'Yes' else 'No' end, \
                    case when r.rolconnlimit >= 0 then r.rolconnlimit::text end, r.rolvaliduntil::text, \
                    (select string_agg(quote_ident(g.rolname), ', ' order by g.rolname) from pg_auth_members m \
                     join pg_roles g on g.oid = m.roleid where m.member = r.oid) \
             from pg_roles r where r.rolname = $1",
        ),
        _ => return Err(Error::Client { message: format!("{name} has no properties to show.") }),
    };
    // Schemas, extensions and roles are looked up by their bare name
    let param = match kind {
        ObjectKind::Schema | ObjectKind::Extension | ObjectKind::Role => split_name(name).join("."),
        _ => name.to_string(),
    };
    let row = one(rows(conn, sql, &[&param])?, name)?;
    Ok(labels.iter().copied().zip(row).filter(|(_, v)| v.is_some() || kind != ObjectKind::Type).collect())
}

fn yes(b: bool) -> String {
    if b { "Yes" } else { "No" }.into()
}

/// An object's COMMENT ON text
pub fn description(conn: &Connection, kind: ObjectKind, name: &str) -> Result<Option<String>> {
    let (class, oid, params) = target(kind, name)?;
    let sql = if class == "pg_authid" {
        format!("select shobj_description({oid}, 'pg_authid')")
    } else {
        format!("select obj_description({oid}, '{class}')")
    };
    Ok(one(rows(conn, &sql, &refs(&params))?, name)?.into_iter().next().flatten())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fixture;

    #[test]
    fn a_tables_columns_say_what_they_are() {
        let Some(conn) = fixture() else { return };
        let columns = columns(&conn, "sales.\"order\"").unwrap();
        let named = |n: &str| columns.iter().find(|c| c.name == n).unwrap();
        assert!(named("id").primary && named("id").not_null);
        assert_eq!(named("id").default.as_deref(), Some("nextval('sales.order_number'::regclass)"));
        assert!(named("customer_id").foreign);
        assert_eq!(named("status").user_type, Some((ObjectKind::Type, "sales.status".to_string())));
        assert_eq!(named("total").user_type, Some((ObjectKind::Domain, "sales.money_value".to_string())));
        assert_eq!(named("total").description.as_deref(), Some("Before the discount"));
        assert!(named("total_net").generated.is_some() && named("total_net").default.is_none());
        assert_eq!(named("discount").type_name, "numeric(5,2)");
        let customer = super::columns(&conn, "sales.customer").unwrap();
        assert_eq!(customer[0].identity, Some("ALWAYS"));
    }

    #[test]
    fn columns_are_found_by_their_name_or_their_relations() {
        let Some(conn) = fixture() else { return };
        let found = find_columns(&conn, "TOTAL").unwrap();
        let named: Vec<_> = found.iter().map(|(r, c)| format!("{r}.{}", c.name)).collect();
        assert!(named.contains(&"sales.\"order\".total_net".to_string()), "{named:?}");
        assert!(
            named.contains(&"sales.totals_by_customer.customer_id".to_string()),
            "by the relation's name: {named:?}"
        );
        let odd = find_columns(&conn, "odd table").unwrap();
        assert!(odd.iter().all(|(r, _)| r == "\"Mixed Case\".\"Odd Table\""), "{odd:?}");
        assert!(!odd.is_empty());
        // Nothing an extension owns, nor the catalog's
        assert!(find_columns(&conn, "relname").unwrap().is_empty());
    }

    #[test]
    fn constraints_indexes_and_triggers() {
        let Some(conn) = fixture() else { return };
        let list = constraints(&conn, "sales.\"order\"").unwrap();
        assert_eq!(list.iter().map(|c| c.kind).collect::<Vec<_>>(), ["PRIMARY KEY", "FOREIGN KEY", "CHECK", "CHECK"]);
        let fk = &list[1];
        assert_eq!(fk.references, Some(("sales.customer".to_string(), vec!["id".to_string()])));
        assert_eq!(fk.on_delete, Some("CASCADE"));
        let indexes = indexes(&conn, "sales.\"order\"").unwrap();
        assert!(indexes[0].primary);
        let open = indexes.iter().find(|i| i.name == "sales.order_open").unwrap();
        assert_eq!(open.predicate.as_deref(), Some("status = 'open'::sales.status"));
        let (lower, table) = index(&conn, "sales.customer_name_lower").unwrap();
        assert_eq!((lower.on.as_str(), table.as_str()), ("lower(name::text)", "sales.customer"));
        let triggers = triggers(&conn, "sales.\"order\"").unwrap();
        assert_eq!(triggers.len(), 1, "not the foreign key's own");
        let t = &triggers[0];
        assert_eq!((t.timing, t.events.as_str(), t.for_each_row), ("BEFORE", "INSERT OR UPDATE", true));
        assert_eq!(t.name, "sales.\"order\".order_touch");
        assert_eq!(t.function, "sales.touch_order()");
    }

    #[test]
    fn routines_types_and_the_rest() {
        let Some(conn) = fixture() else { return };
        let (params, _) = parameters(&conn, "sales.cancel_order(bigint, boolean)").unwrap();
        assert_eq!(
            params.iter().map(|p| (p.name.as_deref(), p.mode)).collect::<Vec<_>>(),
            [(Some("p_order"), "IN"), (Some("p_done"), "INOUT")]
        );
        let (_, returns) = parameters(&conn, "sales.order_total(bigint)").unwrap();
        assert_eq!(returns.as_deref(), Some("numeric"));
        let get = |kind, name: &str, label: &str| {
            properties(&conn, kind, name).unwrap().into_iter().find(|(l, _)| *l == label).and_then(|(_, v)| v)
        };
        assert_eq!(get(ObjectKind::Type, "sales.status", "Values").as_deref(), Some("'open', 'paid', 'cancelled'"));
        assert_eq!(get(ObjectKind::Type, "sales.price_range", "Subtype").as_deref(), Some("numeric"));
        assert_eq!(
            get(ObjectKind::Domain, "sales.money_value", "Check").as_deref(),
            Some("CHECK (VALUE >= 0::numeric)")
        );
        assert_eq!(get(ObjectKind::Sequence, "sales.order_number", "Increment").as_deref(), Some("10"));
        assert_eq!(get(ObjectKind::Sequence, "sales.order_number", "Owned by"), None);
        assert_eq!(get(ObjectKind::Extension, "citext", "Relocatable").as_deref(), Some("Yes"));
        assert_eq!(
            description(&conn, ObjectKind::Function, "sales.order_total(bigint)").unwrap().as_deref(),
            Some("Items in an order")
        );
        assert_eq!(
            description(&conn, ObjectKind::Schema, "sales").unwrap().as_deref(),
            Some("Orders and what they hold")
        );
        assert!(columns(&conn, "sales.nothing").is_err());
    }
}
