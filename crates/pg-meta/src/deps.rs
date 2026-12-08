//! What an object uses and what uses it, from `pg_depend`. A view depends
//! through its rewrite rule, a table through its constraints, defaults and
//! triggers: those parts count as the object itself.

use db_types::ObjectKind;
use pg_core::{Connection, Result};
use serde::Serialize;

use crate::rows;
use crate::table::{refs, target};

/// An object on the other side of a dependency, to open
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dependency {
    pub kind: ObjectKind,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dependencies {
    pub uses: Vec<Dependency>,
    pub used_by: Vec<Dependency>,
}

/// The parts of an object that depend on others in its place: `(classid,
/// objid)` pairs, the object's own among them
const PARTS: &str = "select x.class, x.oid from (values (to_regclass('{class}')::oid, {oid})) x(class, oid) \
     union all select 'pg_rewrite'::regclass, w.oid from pg_rewrite w where '{class}' = 'pg_class' and w.ev_class = {oid} \
     union all select 'pg_constraint'::regclass, c.oid from pg_constraint c \
       where '{class}' = 'pg_class' and c.conrelid = {oid} or '{class}' = 'pg_type' and c.contypid = {oid} \
     union all select 'pg_attrdef'::regclass, d.oid from pg_attrdef d where '{class}' = 'pg_class' and d.adrelid = {oid} \
     union all select 'pg_trigger'::regclass, t.oid from pg_trigger t \
       where '{class}' = 'pg_class' and t.tgrelid = {oid} and not t.tgisinternal";

/// What `(classid, objid)` rows are, as the explorer names them: a rewrite
/// rule is its view, a constraint its table, a trigger itself
const NAMED: &str = "select k.kind, k.name from refs r cross join lateral ( \
     select case c.relkind when 'r' then 'table' when 'p' then 'table' when 'v' then 'view' \
              when 'm' then 'materialized_view' when 'S' then 'sequence' end, \
            quote_ident(n.nspname) || '.' || quote_ident(c.relname) \
     from pg_class c join pg_namespace n on n.oid = c.relnamespace \
     where r.classid = 'pg_class'::regclass and c.oid = r.objid \
     union all \
     select case p.prokind when 'p' then 'procedure' else 'function' end, \
            quote_ident(n.nspname) || '.' || quote_ident(p.proname) || '(' || oidvectortypes(p.proargtypes) || ')' \
     from pg_proc p join pg_namespace n on n.oid = p.pronamespace \
     where r.classid = 'pg_proc'::regclass and p.oid = r.objid \
     union all \
     select case when t.typtype = 'd' then 'domain' when t.typtype in ('e', 'r') \
              or t.typtype = 'c' and (select relkind from pg_class where oid = t.typrelid) = 'c' then 'type' end, \
            quote_ident(n.nspname) || '.' || quote_ident(t.typname) \
     from pg_type t join pg_namespace n on n.oid = t.typnamespace \
     where r.classid = 'pg_type'::regclass and t.oid = r.objid and n.nspname <> 'pg_catalog' \
     union all \
     select case c.relkind when 'm' then 'materialized_view' else 'view' end, \
            quote_ident(n.nspname) || '.' || quote_ident(c.relname) \
     from pg_rewrite w join pg_class c on c.oid = w.ev_class join pg_namespace n on n.oid = c.relnamespace \
     where r.classid = 'pg_rewrite'::regclass and w.oid = r.objid \
     union all \
     select 'trigger', quote_ident(n.nspname) || '.' || quote_ident(c.relname) || '.' || quote_ident(t.tgname) \
     from pg_trigger t join pg_class c on c.oid = t.tgrelid join pg_namespace n on n.oid = c.relnamespace \
     where r.classid = 'pg_trigger'::regclass and t.oid = r.objid and not t.tgisinternal \
     union all \
     select 'table', quote_ident(n.nspname) || '.' || quote_ident(c.relname) \
     from pg_constraint k join pg_class c on c.oid = k.conrelid join pg_namespace n on n.oid = c.relnamespace \
     where r.classid = 'pg_constraint'::regclass and k.oid = r.objid \
     union all \
     select 'table', quote_ident(n.nspname) || '.' || quote_ident(c.relname) \
     from pg_attrdef d join pg_class c on c.oid = d.adrelid join pg_namespace n on n.oid = c.relnamespace \
     where r.classid = 'pg_attrdef'::regclass and d.oid = r.objid \
   ) k(kind, name) where k.kind is not null";

pub fn dependencies(conn: &Connection, kind: ObjectKind, name: &str) -> Result<Dependencies> {
    let (class, oid, params) = target(kind, name)?;
    let parts = PARTS.replace("{class}", class).replace("{oid}", oid);
    let uses = format!(
        "with parts as ({parts}), \
         refs as (select distinct d.refclassid as classid, d.refobjid as objid from pg_depend d join parts p \
                  on d.classid = p.class and d.objid = p.oid where d.deptype in ('n', 'a') \
                  and not exists (select 1 from parts q where q.class = d.refclassid and q.oid = d.refobjid)) \
         {NAMED} order by 1, 2"
    );
    let used_by = format!(
        "with parts as ({parts}), \
         refs as (select distinct d.classid, d.objid from pg_depend d join parts p \
                  on d.refclassid = p.class and d.refobjid = p.oid where d.deptype = 'n' \
                  and not exists (select 1 from parts q where q.class = d.classid and q.oid = d.objid)) \
         {NAMED} order by 1, 2"
    );
    let read = |sql: &str| -> Result<Vec<Dependency>> {
        let mut found: Vec<Dependency> = rows(conn, sql, &refs(&params))?
            .into_iter()
            .filter_map(|r| {
                let kind = kind_named(r.first().cloned().flatten()?.as_str())?;
                Some(Dependency { kind, name: r.get(1).cloned().flatten()? })
            })
            .filter(|d| d.name != name)
            .collect();
        found.dedup();
        Ok(found)
    };
    Ok(Dependencies { uses: read(&uses)?, used_by: read(&used_by)? })
}

fn kind_named(kind: &str) -> Option<ObjectKind> {
    Some(match kind {
        "table" => ObjectKind::Table,
        "view" => ObjectKind::View,
        "materialized_view" => ObjectKind::MaterializedView,
        "sequence" => ObjectKind::Sequence,
        "function" => ObjectKind::Function,
        "procedure" => ObjectKind::Procedure,
        "domain" => ObjectKind::Domain,
        "type" => ObjectKind::Type,
        "trigger" => ObjectKind::Trigger,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fixture;

    fn names(list: &[Dependency]) -> Vec<(ObjectKind, &str)> {
        list.iter().map(|d| (d.kind, d.name.as_str())).collect()
    }

    #[test]
    fn what_uses_what_in_the_fixture() {
        let Some(conn) = fixture() else { return };
        let order = dependencies(&conn, ObjectKind::Table, "sales.\"order\"").unwrap();
        let uses = names(&order.uses);
        assert!(uses.contains(&(ObjectKind::Table, "sales.customer")), "{uses:?}");
        assert!(uses.contains(&(ObjectKind::Sequence, "sales.order_number")), "{uses:?}");
        assert!(uses.contains(&(ObjectKind::Type, "sales.status")), "{uses:?}");
        assert!(uses.contains(&(ObjectKind::Domain, "sales.money_value")), "{uses:?}");
        assert!(uses.contains(&(ObjectKind::Function, "sales.touch_order()")), "{uses:?}");
        let used_by = names(&order.used_by);
        assert!(used_by.contains(&(ObjectKind::View, "sales.open_orders")), "{used_by:?}");
        assert!(used_by.contains(&(ObjectKind::MaterializedView, "sales.totals_by_customer")), "{used_by:?}");
        assert!(used_by.contains(&(ObjectKind::Table, "sales.order_item")), "{used_by:?}");

        let view = dependencies(&conn, ObjectKind::View, "sales.open_orders").unwrap();
        let view_uses = names(&view.uses);
        assert!(view_uses.contains(&(ObjectKind::Table, "sales.customer")), "{view_uses:?}");
        assert!(view_uses.contains(&(ObjectKind::Table, "sales.\"order\"")), "{view_uses:?}");
        // A function written in standard SQL depends on what its body reads
        let total = dependencies(&conn, ObjectKind::Function, "sales.order_total(bigint)").unwrap();
        assert!(names(&total.uses).contains(&(ObjectKind::Table, "sales.order_item")));
        let status = dependencies(&conn, ObjectKind::Type, "sales.status").unwrap();
        assert!(names(&status.used_by).contains(&(ObjectKind::Table, "public.tipos")));
    }
}
