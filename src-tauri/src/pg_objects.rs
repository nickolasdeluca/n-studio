//! A PostgreSQL object's viewer: the same tabs and shapes as Firebird's,
//! filled from `pg-meta`. Read-only in M13: nothing here edits, so no tab
//! offers an action, and the description is not editable.

use db_types::ObjectKind;
use pg_core::Connection;
use pg_meta::deps::Dependency;
use pg_meta::table;

use crate::error::{AppError, AppResult};
use crate::objects::{
    code, flag, mark, number, one, opens, properties, row, some, text, GridRow, GridSection, ObjectRef, TabContent,
    TabInfo, CONSTRAINTS, DATA, DDL, DEPENDENCIES, DESCRIPTION, FIELDS, INDICES, PARAMETERS, PROPERTIES, TRIGGERS,
};

/// A kind's tabs, the first being the one a viewer opens on
pub fn tabs(kind: ObjectKind) -> &'static [TabInfo] {
    match kind {
        ObjectKind::Table => &[FIELDS, CONSTRAINTS, INDICES, DEPENDENCIES, TRIGGERS, DATA, DESCRIPTION, DDL],
        ObjectKind::View => &[FIELDS, DEPENDENCIES, TRIGGERS, DATA, DESCRIPTION, DDL],
        ObjectKind::MaterializedView => &[FIELDS, INDICES, DEPENDENCIES, DATA, DESCRIPTION, DDL],
        ObjectKind::Function | ObjectKind::Procedure => &[DDL, PARAMETERS, DEPENDENCIES, DESCRIPTION],
        ObjectKind::Trigger => &[DDL, DEPENDENCIES, DESCRIPTION],
        ObjectKind::Sequence | ObjectKind::Type | ObjectKind::Domain => &[PROPERTIES, DEPENDENCIES, DESCRIPTION, DDL],
        ObjectKind::Index | ObjectKind::Schema | ObjectKind::Extension | ObjectKind::Role => {
            &[PROPERTIES, DESCRIPTION, DDL]
        }
        // Firebird's kinds, which no PostgreSQL database has
        _ => &[DDL],
    }
}

pub fn content(conn: &Connection, kind: ObjectKind, name: &str, tab: &str) -> AppResult<TabContent> {
    Ok(match (tab, kind) {
        ("ddl", _) => TabContent::Sql { text: pg_meta::ddl::script(conn, kind, name)?, editable: false },
        ("description", _) => {
            TabContent::Text { text: table::description(conn, kind, name)?.unwrap_or_default(), editable: false }
        }
        ("dependencies", _) => {
            let found = pg_meta::deps::dependencies(conn, kind, name)?;
            TabContent::Grid {
                sections: vec![dependencies("Uses", &found.uses), dependencies("Used by", &found.used_by)],
            }
        }
        // A table's rows are changed in the grid when its key tells them apart
        ("data", ObjectKind::Table) => {
            TabContent::Data { sql: format!("select * from {name}"), edit: pg_meta::data::editing(conn, name)? }
        }
        ("data", ObjectKind::View | ObjectKind::MaterializedView) => {
            TabContent::Data { sql: format!("select * from {name}"), edit: None }
        }
        ("fields", ObjectKind::Table | ObjectKind::View | ObjectKind::MaterializedView) => {
            fields(&table::columns(conn, name)?)
        }
        ("constraints", ObjectKind::Table) => constraints(&table::constraints(conn, name)?),
        ("indices", ObjectKind::Table | ObjectKind::MaterializedView) => indexes(&table::indexes(conn, name)?),
        ("triggers", ObjectKind::Table | ObjectKind::View) => triggers(&table::triggers(conn, name)?),
        ("parameters", ObjectKind::Function | ObjectKind::Procedure) => {
            let (list, returns) = table::parameters(conn, name)?;
            parameters(&list, returns)
        }
        ("properties", ObjectKind::Index) => {
            let mut content = properties(table::properties(conn, kind, name)?);
            // The table's row opens the table
            if let TabContent::Grid { sections } = &mut content {
                if let Some(first) = sections[0].rows.first_mut() {
                    let table = first.cells.get(1).cloned().flatten().unwrap_or_default();
                    first.open = Some(ObjectRef { kind: ObjectKind::Table, name: table });
                }
            }
            content
        }
        ("properties", _) => properties(table::properties(conn, kind, name)?),
        _ => return Err(AppError::NotFound { message: format!("There is no {tab} tab for this object.") }),
    })
}

fn fields(columns: &[table::Column]) -> TabContent {
    let rows = columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let cells = vec![
                some((i + 1).to_string()),
                mark(c.primary),
                mark(c.foreign),
                some(&c.name),
                some(&c.type_name),
                mark(c.not_null),
                c.default.clone().or_else(|| c.identity.map(|i| format!("GENERATED {i} AS IDENTITY"))),
                c.generated.clone(),
                c.collation.clone(),
                c.description.clone(),
            ];
            match &c.user_type {
                Some((kind, name)) => opens(cells, *kind, name),
                None => row(cells),
            }
        })
        .collect();
    one(
        vec![
            number("#"),
            flag("PK"),
            flag("FK"),
            text("Name"),
            text("Type"),
            flag("Not null"),
            code("Default"),
            code("Generated"),
            text("Collation"),
            text("Description"),
        ],
        rows,
    )
}

fn constraints(list: &[table::Constraint]) -> TabContent {
    let rows = list
        .iter()
        .map(|c| {
            let cells = vec![
                some(&c.name),
                some(c.kind),
                (!c.columns.is_empty()).then(|| c.columns.join(", ")),
                c.references.as_ref().map(|(table, columns)| format!("{table} ({})", columns.join(", "))),
                c.on_update.map(str::to_string),
                c.on_delete.map(str::to_string),
                some(&c.definition),
            ];
            match &c.references {
                Some((table, _)) => opens(cells, ObjectKind::Table, table),
                None => row(cells),
            }
        })
        .collect();
    one(
        vec![
            text("Name"),
            text("Type"),
            text("On"),
            text("References"),
            text("On update"),
            text("On delete"),
            code("Definition"),
        ],
        rows,
    )
}

fn indexes(list: &[table::Index]) -> TabContent {
    let rows = list
        .iter()
        .map(|i| {
            let cells = vec![
                some(&i.name),
                some(&i.on),
                mark(i.unique),
                mark(i.primary),
                some(&i.method),
                i.predicate.clone(),
                i.constraint.clone(),
            ];
            opens(cells, ObjectKind::Index, &i.name)
        })
        .collect();
    one(
        vec![
            text("Name"),
            code("On"),
            flag("Unique"),
            flag("Primary"),
            text("Method"),
            code("Condition"),
            text("Constraint"),
        ],
        rows,
    )
}

fn triggers(list: &[table::Trigger]) -> TabContent {
    let rows = list
        .iter()
        .map(|t| {
            let cells = vec![
                some(&t.short),
                some(t.timing),
                some(&t.events),
                some(if t.for_each_row { "Row" } else { "Statement" }),
                mark(t.enabled),
                some(&t.function),
            ];
            opens(cells, ObjectKind::Trigger, &t.name)
        })
        .collect();
    one(vec![text("Name"), text("When"), text("Events"), text("For each"), flag("Enabled"), text("Function")], rows)
}

fn parameters(list: &[table::Parameter], returns: Option<String>) -> TabContent {
    let rows: Vec<GridRow> = list
        .iter()
        .enumerate()
        .map(|(i, p)| row(vec![some((i + 1).to_string()), p.name.clone(), some(p.mode), some(&p.type_name)]))
        .collect();
    let mut sections = vec![GridSection::new(None, vec![number("#"), text("Name"), text("Mode"), text("Type")], rows)];
    if let Some(returns) = returns.filter(|r| !r.is_empty()) {
        sections.push(GridSection::new(Some("Returns"), vec![text("Type")], vec![row(vec![some(returns)])]));
    }
    TabContent::Grid { sections }
}

fn dependencies(title: &'static str, list: &[Dependency]) -> GridSection {
    let rows = list.iter().map(|d| opens(vec![some(d.kind.singular()), some(&d.name)], d.kind, &d.name)).collect();
    GridSection::new(Some(title), vec![text("Type"), text("Name")], rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_postgres_kind_has_tabs_it_can_fill() {
        for kind in ObjectKind::POSTGRES.into_iter().chain(ObjectKind::POSTGRES_DATABASE).chain([
            ObjectKind::Trigger,
            ObjectKind::Index,
            ObjectKind::Schema,
        ]) {
            assert!(!tabs(kind).is_empty(), "{kind:?}");
            // Nothing in M13 edits a PostgreSQL object
            assert!(tabs(kind).iter().all(|t| t.id != "grants"), "{kind:?}");
        }
    }

    /// Every tab of every fixture object, against the fixture
    #[test]
    fn the_fixtures_objects_fill_their_tabs() {
        if std::env::var("PG_FIXTURE").as_deref() != Ok("1") {
            return;
        }
        let Some(params) = pg_core::ConnectParams::from_env() else { return };
        let conn = Connection::open(&params).unwrap();
        let mut seen = 0;
        for kind in ObjectKind::POSTGRES {
            for schema in pg_meta::schemas(&conn).unwrap() {
                for object in pg_meta::objects(&conn, kind, Some(&schema)).unwrap() {
                    for tab in tabs(kind) {
                        if let Err(e) = content(&conn, kind, &object.name, tab.id) {
                            panic!("{kind:?} {} {}: {e:?}", object.name, tab.id);
                        }
                        seen += 1;
                    }
                }
            }
        }
        for kind in ObjectKind::POSTGRES_DATABASE {
            for object in pg_meta::objects(&conn, kind, None).unwrap() {
                for tab in tabs(kind) {
                    content(&conn, kind, &object.name, tab.id).unwrap();
                }
            }
        }
        for (kind, name) in [
            (ObjectKind::Trigger, "sales.\"order\".order_touch"),
            (ObjectKind::Index, "sales.order_open"),
            (ObjectKind::Schema, "sales"),
        ] {
            for tab in tabs(kind) {
                content(&conn, kind, name, tab.id).unwrap();
            }
        }
        assert!(seen > 50, "{seen}");
    }
}
