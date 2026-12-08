//! Against a live server, named by the `FB_*` environment variables (see
//! `ConnectParams::from_env`). Skipped without them. With `FB_FIXTURE=1` the
//! database is taken to be the one docker/seed builds, and checked object by
//! object.

use fb_core::{ConnectParams, Connection};
use fb_meta::{
    counts, dependencies, extract, objects, table, tables, ConstraintKind, DbObject, Dependency, Generation, ObjectKind,
};

fn connect() -> Option<Connection> {
    let Some(params) = ConnectParams::from_env() else {
        eprintln!("FB_DB not set: skipping live test");
        return None;
    };
    Some(Connection::open(&params).expect("connect"))
}

fn names(objects: &[DbObject]) -> Vec<&str> {
    objects.iter().map(|o| o.name.as_str()).collect()
}

#[test]
fn counts_agree_with_the_lists() {
    let Some(conn) = connect() else { return };
    let counts = counts(&conn).unwrap();
    let kinds: Vec<_> = Generation::of(conn.info()).kinds().collect();
    assert_eq!(counts.iter().map(|(k, _)| *k).collect::<Vec<_>>(), kinds);

    for (kind, count) in counts {
        let mut list = objects(&conn, kind).unwrap();
        let mut count = count;
        if list.len() as u64 != count {
            // Another test may have made one in between: on Firebird 5 the
            // profiler's first session makes its role and tables
            count = fb_meta::counts(&conn).unwrap().into_iter().find(|(k, _)| *k == kind).unwrap().1;
            list = objects(&conn, kind).unwrap();
        }
        assert_eq!(list.len() as u64, count, "{kind:?}");
        let mut sorted = names(&list);
        sorted.sort();
        assert_eq!(names(&list), sorted, "{kind:?} comes back by name");
        for o in &list {
            assert!(!o.name.is_empty() && o.name.trim() == o.name, "{kind:?} {o:?}");
            assert!(
                !o.name.starts_with("RDB$") && !o.name.starts_with("MON$") || kind == ObjectKind::Index,
                "{kind:?}: system object {o:?}"
            );
        }
    }
}

#[test]
fn the_fixture_lists_what_it_seeded() {
    if std::env::var("FB_FIXTURE").as_deref() != Ok("1") {
        return;
    }
    let Some(conn) = connect() else { return };
    let fb3 = Generation::of(conn.info()) == Generation::Fb3;
    let major = conn.info().major;
    // What the fixture seeded: on Firebird 5 the profiler test, running
    // beside this one, makes its own PLG$ tables, sequence and indices
    let list = |kind| {
        let mut found = objects(&conn, kind).unwrap();
        found.retain(|o| !o.name.starts_with("PLG$"));
        found
    };

    assert_eq!(names(&list(ObjectKind::Domain)), ["D_FLAG", "D_ID", "D_MONEY"]);
    let mut tables = vec!["BULK_ROWS", "CMP_SOURCE", "CMP_TARGET", "PEDIDO", "PEDIDO_ITEM", "TIPOS"];
    if major >= 3 {
        tables.push("TIPOS_FB3");
    }
    if major >= 4 {
        tables.push("TIPOS_FB4");
    }
    assert_eq!(names(&list(ObjectKind::Table)), tables);
    assert_eq!(names(&list(ObjectKind::View)), ["V_EVEN", "V_PEDIDO_TOTAL", "V_TIPOS"]);
    assert_eq!(names(&list(ObjectKind::Procedure)), ["P_EVEN", "P_FIXTURE", "P_ODD", "P_PEDIDO_TOTAL", "P_SEED_BULK"]);
    // The identity column's sequence is the engine's, not the user's
    assert_eq!(names(&list(ObjectKind::Generator)), ["GEN_TIPOS_ID"]);
    assert_eq!(names(&list(ObjectKind::Exception)), ["E_FIXTURE"]);
    assert_eq!(
        list(ObjectKind::Trigger),
        [DbObject { name: "TIPOS_BI".into(), parent: Some("TIPOS".into()), description: None, label: None }]
    );
    let indices = list(ObjectKind::Index);
    let idx = indices.iter().find(|o| o.name == "IDX_BULK_NOME").expect("IDX_BULK_NOME");
    assert_eq!(idx.parent.as_deref(), Some("BULK_ROWS"));
    if fb3 {
        assert_eq!(names(&list(ObjectKind::Package)), ["PKG_FIXTURE"]);
        // PKG_FIXTURE.DOBRO belongs under its package
        assert_eq!(names(&list(ObjectKind::Function)), Vec::<&str>::new());
    }
}

#[test]
fn the_completion_catalog_agrees_with_the_lists() {
    use fb_meta::complete::{catalog, RelationKind};
    let Some(conn) = connect() else { return };
    let started = std::time::Instant::now();
    let catalog = catalog(&conn).unwrap();
    let columns: usize = catalog.relations.iter().map(|r| r.columns.len()).sum();
    eprintln!(
        "catalog: {} relations, {columns} columns, {} other names, {} foreign keys in {:?}",
        catalog.relations.len(),
        catalog.others.len(),
        catalog.references.len(),
        started.elapsed()
    );
    assert!(catalog.relations.iter().flat_map(|r| &r.columns).all(|c| !c.data_type.is_empty()));

    let of = |kind: RelationKind| {
        catalog.relations.iter().filter(|r| r.kind == kind).map(|r| r.word.name.as_str()).collect::<Vec<_>>()
    };
    let tables = objects(&conn, ObjectKind::Table).unwrap();
    let views = objects(&conn, ObjectKind::View).unwrap();
    assert_eq!(of(RelationKind::Table), names(&tables));
    assert_eq!(of(RelationKind::View), names(&views));
    assert!(catalog.relations.iter().all(|r| !r.columns.is_empty()));
    // A name is written bare or in quotes, and never changed
    for word in catalog.relations.iter().flat_map(|r| std::iter::once(&r.word).chain(r.columns.iter().map(|c| &c.word))) {
        assert!(word.sql == word.name || word.sql == format!("\"{}\"", word.name.replace('"', "\"\"")));
    }
    let procedures = objects(&conn, ObjectKind::Procedure).unwrap();
    let listed = catalog.others.iter().filter(|o| o.kind == ObjectKind::Procedure).count();
    assert_eq!(listed, procedures.len());
}

#[test]
fn the_fixture_completes_its_names() {
    use fb_meta::complete::{catalog, Key, RelationKind};
    let Some(conn) = fixture() else { return };
    let catalog = catalog(&conn).unwrap();
    let relation = |name: &str| catalog.relations.iter().find(|r| r.word.name == name).expect(name);
    let columns = |name: &str| relation(name).columns.iter().map(|c| c.word.name.as_str()).collect::<Vec<_>>();

    // Columns in declared order, computed ones among them
    assert_eq!(columns("PEDIDO_ITEM"), ["PEDIDO", "ITEM", "QTD", "PRECO", "TOTAL", "PAGO"]);
    assert_eq!(relation("PEDIDO_ITEM").kind, RelationKind::Table);
    assert_eq!(columns("V_PEDIDO_TOTAL"), ["PEDIDO", "TOTAL"]);
    assert_eq!(relation("V_PEDIDO_TOTAL").kind, RelationKind::View);
    assert_eq!(relation("RDB$DATABASE").kind, RelationKind::System);
    assert!(columns("RDB$RELATIONS").contains(&"RDB$RELATION_NAME"));
    // Each relation once, by name
    assert!(catalog.relations.windows(2).all(|w| w[0].word.name < w[1].word.name));

    let other = |name: &str| catalog.others.iter().find(|o| o.word.name == name).map(|o| o.kind);
    assert_eq!(other("P_FIXTURE"), Some(ObjectKind::Procedure));
    assert_eq!(other("GEN_TIPOS_ID"), Some(ObjectKind::Generator));
    assert_eq!(other("E_FIXTURE"), Some(ObjectKind::Exception));
    assert_eq!(other("D_MONEY"), Some(ObjectKind::Domain));
    // A column's type as it would be declared, a domain's seen through
    let types = |name: &str| relation(name).columns.iter().map(|c| c.data_type.as_str()).collect::<Vec<_>>();
    assert_eq!(types("PEDIDO_ITEM")[1..3], ["SMALLINT", "NUMERIC(9,3)"]);
    // The keys a column is part of, the primary one first
    let keys = |name: &str| relation(name).columns.iter().map(|c| c.key).collect::<Vec<_>>();
    let (primary, unique) = (Some(Key::Primary), Some(Key::Unique));
    assert_eq!(keys("PEDIDO_ITEM"), [primary, primary, None, None, None, None]);
    let pedido: Vec<_> = relation("PEDIDO").columns.iter().map(|c| (c.word.name.as_str(), c.key)).collect();
    assert!(pedido.contains(&("ID", primary)) && pedido.contains(&("CLIENTE", unique)) && pedido.contains(&("EMISSAO", unique)));
    assert!(keys("V_PEDIDO_TOTAL").iter().all(Option::is_none));
    // Where each is in its key, which is the order a list shows them in
    let at = |name: &str, column: &str| relation(name).columns.iter().find(|c| c.word.name == column).unwrap().key_position;
    assert_eq!((at("PEDIDO_ITEM", "PEDIDO"), at("PEDIDO_ITEM", "ITEM"), at("PEDIDO_ITEM", "QTD")), (Some(0), Some(1), None));
    assert_eq!((at("PEDIDO", "ID"), at("PEDIDO", "CLIENTE"), at("PEDIDO", "EMISSAO")), (Some(0), Some(0), Some(1)));
    // The foreign keys a join is written from
    let reference = catalog.references.iter().find(|r| r.name == "FK_ITEM_PEDIDO").expect("FK_ITEM_PEDIDO");
    assert_eq!((reference.from.as_str(), reference.to.as_str()), ("PEDIDO_ITEM", "PEDIDO"));
    assert_eq!((&reference.from_columns, &reference.to_columns), (&vec!["PEDIDO".to_string()], &vec!["ID".to_string()]));
    // What DDL names, opened though not completed
    assert_eq!(other("TIPOS_BI"), Some(ObjectKind::Trigger));
    assert_eq!(other("IDX_ITEM_PRECO"), Some(ObjectKind::Index));
    // A relation is not among the others
    assert_eq!(other("PEDIDO"), None);
}

fn fixture() -> Option<Connection> {
    if std::env::var("FB_FIXTURE").as_deref() != Ok("1") {
        return None;
    }
    connect()
}

/// A few of a list, from its start, middle and end
fn sample<T: Clone>(list: &[T], n: usize) -> Vec<T> {
    if list.len() <= n {
        return list.to_vec();
    }
    (0..n).map(|i| list[i * (list.len() - 1) / (n - 1)].clone()).collect()
}

#[test]
fn every_kind_scripts_and_resolves_its_dependencies() {
    let Some(conn) = connect() else { return };
    for kind in Generation::of(conn.info()).kinds() {
        for object in sample(&objects(&conn, kind).unwrap(), 4) {
            let ddl = extract::script(&conn, kind, &object.name).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert!(ddl.ends_with(";\n") || ddl.ends_with("SET TERM ; ^\n"), "{kind:?} DDL ends oddly");
            // `TYPE <code>` is what an unknown type renders as; a blob's
            // `SUB_TYPE 0` is not one
            let types = ddl.replace("SUB_TYPE", "");
            assert!(
                !types.contains("TYPE 0") && !types.contains("TYPE -"),
                "{kind:?}: a type the catalog reader does not know"
            );
            dependencies(&conn, kind, &object.name).unwrap_or_else(|e| panic!("{kind:?} dependencies: {e}"));
        }
    }
}

#[test]
fn all_tables_at_once_read_as_each_alone() {
    let Some(conn) = connect() else { return };
    let listed = objects(&conn, ObjectKind::Table).unwrap();
    let all = tables(&conn, None).unwrap();
    assert_eq!(all.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), names(&listed));
    for one in sample(&all, 5) {
        assert!(!one.columns.is_empty(), "a table without columns");
        assert_eq!(table(&conn, &one.name).unwrap(), one);
        for c in &one.constraints {
            assert_eq!(c.columns.is_empty(), c.kind == ConstraintKind::Check, "only a check has no key columns");
            if let Some(r) = &c.references {
                assert_eq!(r.columns.len(), c.columns.len(), "a foreign key pairs its columns");
            }
        }
    }
}

#[test]
fn the_fixture_scripts_as_it_was_declared() {
    let Some(conn) = fixture() else { return };
    let ddl = |kind, name| extract::script(&conn, kind, name).unwrap();

    assert_eq!(
        ddl(ObjectKind::Table, "PEDIDO"),
        "\
CREATE TABLE PEDIDO (
    ID       D_ID,
    CLIENTE  VARCHAR(60) NOT NULL,
    EMISSAO  DATE DEFAULT CURRENT_DATE NOT NULL
);

ALTER TABLE PEDIDO ADD CONSTRAINT PK_PEDIDO PRIMARY KEY (ID);
ALTER TABLE PEDIDO ADD CONSTRAINT UQ_PEDIDO UNIQUE (CLIENTE, EMISSAO);

CREATE INDEX IDX_PEDIDO_CLIENTE ON PEDIDO COMPUTED BY (UPPER(CLIENTE));

COMMENT ON TABLE PEDIDO IS 'Orders';
COMMENT ON COLUMN PEDIDO.CLIENTE IS 'Who it''s for';
"
    );
    assert_eq!(
        ddl(ObjectKind::Table, "PEDIDO_ITEM"),
        "\
CREATE TABLE PEDIDO_ITEM (
    PEDIDO  D_ID,
    ITEM    SMALLINT NOT NULL,
    QTD     NUMERIC(9,3) DEFAULT 1 NOT NULL,
    PRECO   D_MONEY,
    TOTAL   COMPUTED BY (QTD * PRECO),
    PAGO    D_FLAG
);

ALTER TABLE PEDIDO_ITEM ADD CONSTRAINT PK_PEDIDO_ITEM PRIMARY KEY (PEDIDO, ITEM);
ALTER TABLE PEDIDO_ITEM ADD CONSTRAINT FK_ITEM_PEDIDO FOREIGN KEY (PEDIDO) REFERENCES PEDIDO (ID) ON DELETE CASCADE;
ALTER TABLE PEDIDO_ITEM ADD CONSTRAINT CK_ITEM_QTD CHECK (QTD > 0);

CREATE DESCENDING INDEX IDX_ITEM_PRECO ON PEDIDO_ITEM (PRECO);
"
    );
    // Firebird 2 keeps the query's indentation, later versions drop it
    let query = if conn.info().major >= 3 { "SELECT" } else { "  SELECT" };
    assert_eq!(
        ddl(ObjectKind::View, "V_PEDIDO_TOTAL"),
        format!(
            "\
CREATE OR ALTER VIEW V_PEDIDO_TOTAL (
    PEDIDO,
    TOTAL)
AS
{query} I.PEDIDO, SUM(I.TOTAL) FROM PEDIDO_ITEM I GROUP BY I.PEDIDO;
"
        )
    );
    assert_eq!(
        ddl(ObjectKind::Procedure, "P_PEDIDO_TOTAL"),
        "\
SET TERM ^ ;

CREATE OR ALTER PROCEDURE P_PEDIDO_TOTAL (
    P_PEDIDO TYPE OF D_ID,
    P_MINIMO NUMERIC(18,4) = 0)
RETURNS (
    R_TOTAL TYPE OF COLUMN PEDIDO_ITEM.PRECO)
AS
BEGIN
  SELECT V.TOTAL FROM V_PEDIDO_TOTAL V WHERE V.PEDIDO = :P_PEDIDO INTO :R_TOTAL;
  IF (R_TOTAL < P_MINIMO) THEN
    EXCEPTION E_FIXTURE;
  SUSPEND;
END^

SET TERM ; ^
"
    );
    assert_eq!(
        ddl(ObjectKind::Trigger, "TIPOS_BI"),
        "\
SET TERM ^ ;

CREATE OR ALTER TRIGGER TIPOS_BI FOR TIPOS
ACTIVE BEFORE INSERT POSITION 0
AS
BEGIN
  IF (NEW.ID IS NULL) THEN
    NEW.ID = GEN_ID(GEN_TIPOS_ID, 1);
END^

SET TERM ; ^
"
    );
    assert_eq!(
        ddl(ObjectKind::Domain, "D_FLAG"),
        "CREATE DOMAIN D_FLAG AS CHAR(1)\n    DEFAULT 'N'\n    CHECK (VALUE IN ('S','N'));\n"
    );
    assert_eq!(ddl(ObjectKind::Domain, "D_ID"), "CREATE DOMAIN D_ID AS INTEGER\n    NOT NULL;\n");
    assert_eq!(ddl(ObjectKind::Exception, "E_FIXTURE"), "CREATE EXCEPTION E_FIXTURE 'fixture exception';\n");
    assert_eq!(ddl(ObjectKind::Index, "IDX_BULK_NOME"), "CREATE INDEX IDX_BULK_NOME ON BULK_ROWS (NOME);\n");
    assert!(ddl(ObjectKind::Generator, "GEN_TIPOS_ID").starts_with("CREATE SEQUENCE GEN_TIPOS_ID;\n"));

    // A table brings its triggers, and says which of its columns are not in
    // the database's own character set
    let tipos = ddl(ObjectKind::Table, "TIPOS");
    assert!(tipos.contains("    C_NUMERIC_18_4  NUMERIC(18,4),\n"), "{tipos}");
    assert!(tipos.contains("    C_BLOB_TEXT     BLOB SUB_TYPE TEXT"), "{tipos}");
    assert!(tipos.contains("    C_BLOB_BIN      BLOB SUB_TYPE 0,\n"), "{tipos}");
    assert!(tipos.contains("CREATE OR ALTER TRIGGER TIPOS_BI FOR TIPOS\n"), "{tipos}");
    for charset in ["WIN1252", "UTF8", "NONE"] {
        let declared = tipos.contains(&format!("VARCHAR(100) CHARACTER SET {charset}"));
        assert_eq!(declared, conn.info().charset != charset, "{charset} in {tipos}");
    }

    if conn.info().major >= 3 {
        let fb3 = ddl(ObjectKind::Table, "TIPOS_FB3");
        assert!(fb3.contains("    ID         INTEGER GENERATED BY DEFAULT AS IDENTITY"), "{fb3}");
        assert!(fb3.contains("    C_BOOLEAN  BOOLEAN\n"), "{fb3}");
        let package = ddl(ObjectKind::Package, "PKG_FIXTURE");
        assert!(package.contains("CREATE OR ALTER PACKAGE PKG_FIXTURE\nAS\nBEGIN\n"), "{package}");
        assert!(package.contains("RECREATE PACKAGE BODY PKG_FIXTURE\nAS\nBEGIN\n"), "{package}");
    }
    if conn.info().major >= 4 {
        let fb4 = ddl(ObjectKind::Table, "TIPOS_FB4");
        for declared in
            ["DECFLOAT(16)", "DECFLOAT(34)", "NUMERIC(38,10)", "TIMESTAMP WITH TIME ZONE", "TIME WITH TIME ZONE"]
        {
            assert!(fb4.contains(declared), "{declared} in {fb4}");
        }
    }
}

#[test]
fn the_fixture_knows_what_uses_what() {
    let Some(conn) = fixture() else { return };
    let has = |list: &[Dependency], kind, what: &str, name: &str| {
        list.iter().any(|d| d.kind == Some(kind) && d.what == what && d.name == name)
    };

    let item = dependencies(&conn, ObjectKind::Table, "PEDIDO_ITEM").unwrap();
    assert!(has(&item.uses, ObjectKind::Table, "Foreign key", "PEDIDO"), "{item:?}");
    for domain in ["D_ID", "D_MONEY", "D_FLAG"] {
        assert!(has(&item.uses, ObjectKind::Domain, "Domain", domain), "{domain}: {item:?}");
    }
    assert!(!item.uses.iter().any(|d| d.name == "PEDIDO_ITEM"), "its computed column is no dependency: {item:?}");
    assert!(has(&item.used_by, ObjectKind::View, "View", "V_PEDIDO_TOTAL"), "{item:?}");

    let order = dependencies(&conn, ObjectKind::Table, "PEDIDO").unwrap();
    let key = order.used_by.iter().find(|d| d.what == "Foreign key").expect("the foreign key to PEDIDO");
    assert_eq!((key.name.as_str(), key.detail.as_deref()), ("PEDIDO_ITEM", Some("FK_ITEM_PEDIDO")));

    let total = dependencies(&conn, ObjectKind::Procedure, "P_PEDIDO_TOTAL").unwrap();
    assert!(has(&total.uses, ObjectKind::View, "View", "V_PEDIDO_TOTAL"), "{total:?}");
    assert!(has(&total.uses, ObjectKind::Exception, "Exception", "E_FIXTURE"), "{total:?}");

    let exception = dependencies(&conn, ObjectKind::Exception, "E_FIXTURE").unwrap();
    assert!(has(&exception.used_by, ObjectKind::Procedure, "Procedure", "P_PEDIDO_TOTAL"), "{exception:?}");

    let generator = dependencies(&conn, ObjectKind::Generator, "GEN_TIPOS_ID").unwrap();
    let trigger = generator.used_by.iter().find(|d| d.name == "TIPOS_BI").expect("the trigger that uses it");
    assert_eq!((trigger.kind, trigger.detail.as_deref()), (Some(ObjectKind::Trigger), Some("TIPOS")));

    let view = dependencies(&conn, ObjectKind::View, "V_PEDIDO_TOTAL").unwrap();
    assert!(has(&view.uses, ObjectKind::Table, "Table", "PEDIDO_ITEM"), "{view:?}");
    assert!(has(&view.used_by, ObjectKind::Procedure, "Procedure", "P_PEDIDO_TOTAL"), "{view:?}");
}

#[test]
fn a_selection_scripts_in_an_order_that_runs() {
    let Some(conn) = fixture() else { return };
    let pick = |kind, name: &str| (kind, name.to_string());
    let script = fb_meta::ddl::script(
        &extract::selection(
            &conn,
            &[
                pick(ObjectKind::Trigger, "TIPOS_BI"),
                pick(ObjectKind::View, "V_PEDIDO_TOTAL"),
                pick(ObjectKind::Table, "PEDIDO_ITEM"),
                pick(ObjectKind::Table, "PEDIDO"),
                pick(ObjectKind::Table, "TIPOS"),
                pick(ObjectKind::Index, "IDX_ITEM_PRECO"),
                pick(ObjectKind::Domain, "D_ID"),
            ],
        )
        .unwrap(),
    );
    let at = |text: &str| script.find(text).unwrap_or_else(|| panic!("{text} in {script}"));
    assert!(at("CREATE DOMAIN D_ID") < at("CREATE TABLE PEDIDO_ITEM ("), "{script}");
    // The referenced table was picked after the one referencing it
    assert!(at("CREATE TABLE PEDIDO_ITEM (") < at("CREATE TABLE PEDIDO ("), "{script}");
    assert!(at("CREATE TABLE PEDIDO (") < at("ADD CONSTRAINT FK_ITEM_PEDIDO FOREIGN KEY"), "{script}");
    assert!(at("CREATE TABLE TIPOS (") < at("ADD CONSTRAINT FK_ITEM_PEDIDO FOREIGN KEY"), "{script}");
    assert!(at("ADD CONSTRAINT FK_ITEM_PEDIDO FOREIGN KEY") < at("CREATE OR ALTER VIEW V_PEDIDO_TOTAL"), "{script}");
    assert!(at("CREATE OR ALTER VIEW V_PEDIDO_TOTAL") < at("CREATE OR ALTER TRIGGER TIPOS_BI"), "{script}");
    // What came with its table is there once
    for once in ["CREATE OR ALTER TRIGGER TIPOS_BI", "CREATE DESCENDING INDEX IDX_ITEM_PRECO"] {
        assert_eq!(script.matches(once).count(), 1, "{once} in {script}");
    }
    assert!(script.ends_with("SET TERM ; ^\n"), "{script}");
}

#[test]
fn the_fixture_grants_what_it_was_told_to() {
    let Some(conn) = fixture() else { return };
    let ddl = |kind, name| extract::script(&conn, kind, name).unwrap();

    // What the owner holds for having created the table is not a grant
    let table = ddl(ObjectKind::Table, "BULK_ROWS");
    assert!(
        table.ends_with(
            "\n\
GRANT SELECT ON BULK_ROWS TO PROCEDURE P_FIXTURE;
GRANT SELECT, UPDATE (NOME, VALOR) ON BULK_ROWS TO ROLE R_FIXTURE;
GRANT ALL ON BULK_ROWS TO U_FIXTURE WITH GRANT OPTION;
"
        ),
        "{table}"
    );
    assert_eq!(table.lines().filter(|line| line.starts_with("GRANT ")).count(), 3, "{table}");
    let view = ddl(ObjectKind::View, "V_TIPOS");
    assert!(view.ends_with("\nGRANT SELECT ON V_TIPOS TO PUBLIC;\n"), "{view}");
    let procedure = ddl(ObjectKind::Procedure, "P_SEED_BULK");
    assert!(procedure.ends_with("SET TERM ; ^\n\nGRANT EXECUTE ON PROCEDURE P_SEED_BULK TO U_FIXTURE;\n"), "{procedure}");
    assert_eq!(ddl(ObjectKind::Role, "R_FIXTURE"), "CREATE ROLE R_FIXTURE;\n\nGRANT R_FIXTURE TO U_FIXTURE WITH ADMIN OPTION;\n");
    // An object nobody was granted anything on says nothing of grants
    assert!(!ddl(ObjectKind::Table, "PEDIDO").contains("GRANT"));

    let held = fb_meta::grant::held_by_role(&conn, "R_FIXTURE").unwrap();
    let held: Vec<_> = held.iter().map(|g| (g.object.as_str(), g.privilege, g.column.as_deref())).collect();
    assert_eq!(held, [("BULK_ROWS", 'S', None), ("BULK_ROWS", 'U', Some("NOME")), ("BULK_ROWS", 'U', Some("VALOR"))]);

    // In a selection the grants wait for whatever they are granted to
    let picked = [(ObjectKind::Table, "BULK_ROWS".to_string()), (ObjectKind::Procedure, "P_FIXTURE".to_string())];
    let script = fb_meta::ddl::script(&extract::selection(&conn, &picked).unwrap());
    let at = |text: &str| script.find(text).unwrap_or_else(|| panic!("{text} in {script}"));
    assert!(at("PROCEDURE P_FIXTURE") < at("GRANT SELECT ON BULK_ROWS TO PROCEDURE P_FIXTURE"), "{script}");
    assert_eq!(script.matches("GRANT ALL ON BULK_ROWS").count(), 1, "{script}");
}

/// Where `CREATE OR ALTER <what> <name>` is in a script: every place, in
/// order. A longer name that starts the same is not it.
fn creations(script: &str, what: &str, name: &str) -> Vec<usize> {
    let wanted = format!("CREATE OR ALTER {what} {name}");
    script
        .match_indices(&wanted)
        .filter(|(at, _)| {
            let after = script[at + wanted.len()..].chars().next();
            !after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$')
        })
        .map(|(at, _)| at)
        .collect()
}

#[test]
fn routines_that_call_each_other_are_declared_first() {
    let Some(conn) = fixture() else { return };
    let pick = |kind, name: &str| (kind, name.to_string());
    let picked = [
        pick(ObjectKind::View, "V_EVEN"),
        pick(ObjectKind::Procedure, "P_ODD"),
        pick(ObjectKind::Procedure, "P_EVEN"),
        pick(ObjectKind::Procedure, "P_FIXTURE"),
    ];
    let script = fb_meta::ddl::script(&extract::selection(&conn, &picked).unwrap());
    let even = creations(&script, "PROCEDURE", "P_EVEN");
    let odd = creations(&script, "PROCEDURE", "P_ODD");
    let view = creations(&script, "VIEW", "V_EVEN");
    // Each of the two is there empty, then whole; the view after both
    assert_eq!((even.len(), odd.len(), view.len()), (2, 2, 1), "{script}");
    assert!(even[0] < odd[1] && odd[0] < even[1], "{script}");
    assert!(even[0] < view[0], "{script}");
    assert!(script.contains("CREATE OR ALTER PROCEDURE P_EVEN (\n    N INTEGER)\nRETURNS (\n    R SMALLINT)\nAS\nBEGIN\n    SUSPEND;\nEND^"), "{script}");
    // One that calls nobody back is there once
    assert_eq!(creations(&script, "PROCEDURE", "P_FIXTURE").len(), 1, "{script}");
}

/// On any database: whatever a routine or a view of a selection uses, of
/// the selection, is created before it is defined
#[test]
fn a_selection_creates_nothing_before_what_it_uses() {
    let Some(conn) = connect() else { return };
    let dialect = conn.info().dialect;
    let mut picked = Vec::new();
    for kind in [ObjectKind::Procedure, ObjectKind::View] {
        let list = objects(&conn, kind).unwrap();
        picked.extend(sample(&list, 40).into_iter().map(|o| (kind, o.name)));
    }
    let script = fb_meta::ddl::script(&extract::selection(&conn, &picked).unwrap());
    let what = |kind| if kind == ObjectKind::View { "VIEW" } else { "PROCEDURE" };
    let places = |kind, name: &str| creations(&script, what(kind), &fb_meta::quote(name, dialect));
    for (kind, name) in &picked {
        let defined = *places(*kind, name).last().unwrap_or_else(|| panic!("{kind:?} {name} is not in the script"));
        for used in dependencies(&conn, *kind, name).unwrap().uses {
            let Some(used_kind) = used.kind.filter(|k| matches!(k, ObjectKind::Procedure | ObjectKind::View)) else { continue };
            if used.detail.is_some() && used_kind == ObjectKind::Procedure || (used_kind, &used.name) == (*kind, name) {
                continue;
            }
            if !picked.contains(&(used_kind, used.name.clone())) {
                continue;
            }
            let created = places(used_kind, &used.name)[0];
            assert!(created < defined, "a {kind:?} is defined before the {used_kind:?} it uses is created");
        }
    }
}

/// On any database: a table has a key its rows are changed by, or its rows
/// are not changed at all. Statements are written, never run.
#[test]
fn rows_are_changed_by_a_key_or_not_at_all() {
    use fb_meta::data::{editing, statements, RowChanges};
    let Some(conn) = connect() else { return };
    let ctx = fb_meta::ddl::Context::of(conn.info());
    for object in sample(&objects(&conn, ObjectKind::Table).unwrap(), 12) {
        let table = table(&conn, &object.name).unwrap();
        let delete = |key: usize| RowChanges { deletes: vec![vec![Some("1".to_string()); key]], ..RowChanges::default() };
        match editing(&table) {
            Some(editing) => {
                assert!(!editing.key.is_empty());
                assert!(editing.key.iter().all(|k| table.columns.iter().any(|c| &c.name == k)));
                let written = statements(&table, &delete(editing.key.len()), &ctx).unwrap();
                assert_eq!(written.len(), 1);
                assert!(written[0].sql.starts_with("DELETE FROM ") && written[0].sql.contains(" WHERE "));
            }
            None => assert!(statements(&table, &delete(1), &ctx).is_err()),
        }
    }
}

/// The statements a grid's changes become are ones the server takes, on
/// every version: run in a transaction that is rolled back
#[test]
fn the_fixtures_rows_change_as_the_grid_says() {
    use fb_core::{ExecuteOptions, TxEnd, TxOptions};
    use fb_meta::data::{editing, statements, Assign, RowChanges, RowUpdate};
    let Some(conn) = fixture() else { return };
    let ctx = fb_meta::ddl::Context::of(conn.info());
    let pedido = table(&conn, "PEDIDO").unwrap();
    assert_eq!(editing(&pedido).unwrap().key, ["ID"]);
    let set = |column: &str, value: &str| Assign { column: column.into(), value: Some(value.into()) };
    let key = vec![Some("990001".to_string())];

    let tx = conn.begin(TxOptions::default()).unwrap();
    let run = |changes: RowChanges| {
        let written = statements(&pedido, &changes, &ctx).unwrap();
        assert_eq!(written.len(), 1);
        conn.execute(tx, &written[0].sql, vec![], ExecuteOptions::default()).unwrap().records
    };
    // The date left out takes its default
    let inserted = run(RowChanges { inserts: vec![vec![set("ID", "990001"), set("CLIENTE", "O'Neil")]], ..RowChanges::default() });
    assert_eq!(inserted.inserted, 1);
    let updated = run(RowChanges {
        updates: vec![RowUpdate { key: key.clone(), set: vec![set("CLIENTE", "Ana"), set("EMISSAO", " 2024-02-29 ")] }],
        ..RowChanges::default()
    });
    assert_eq!(updated.updated, 1);
    let deleted = run(RowChanges { deletes: vec![key], ..RowChanges::default() });
    assert_eq!(deleted.deleted, 1);
    conn.end(tx, TxEnd::Rollback).unwrap();
}


/// Reads only: who is attached is asked of any database
#[test]
fn the_monitor_sees_this_connection() {
    use fb_meta::monitor;
    let Some(conn) = connect() else { return };

    let database = monitor::database(&conn).unwrap().expect("mon$database has a row");
    assert_eq!(database.page_size, conn.info().page_size as i64);
    assert!(database.next_transaction >= database.oldest_transaction, "{database:?}");
    assert!(database.created.as_deref().is_some_and(|c| c.len() == 19), "{:?}", database.created);

    let attachments = monitor::attachments(&conn).unwrap();
    let own: Vec<_> = attachments.iter().filter(|a| a.current).collect();
    assert_eq!(own.len(), 1, "one attachment is this one");
    assert!(own[0].user.is_some() && !own[0].system && own[0].since.is_some());
    assert!(own[0].page_fetches > 0);

    // Each reader is a transaction, so it sees itself, and its own statement
    let transactions = monitor::transactions(&conn).unwrap();
    assert!(transactions.iter().any(|t| t.attachment == own[0].id && t.read_only && t.active));
    let statements = monitor::statements(&conn, true).unwrap();
    let this = statements.iter().find(|s| s.attachment == own[0].id).expect("the statement reading them");
    assert!(this.sql.as_deref().is_some_and(|s| s.contains("mon$statements")), "{:?}", this.state);
    // That statement ended with its query: its text is no longer there to read
    assert_eq!(monitor::statement_text(&conn, this.id).unwrap(), None);

    let memory = monitor::memory(&conn).unwrap();
    // The database's own counters are 0 on Classic, where each connection is
    // a process: only the attachments' are there on every architecture
    assert!(memory.peak >= memory.used, "{memory:?}");
    assert!(memory.attachments.iter().any(|a| a.id == own[0].id && a.used > 0), "{memory:?}");
    // Its own statement is the one reading: never listed
    assert!(memory.statements.iter().all(|s| s.attachment != own[0].id), "{memory:?}");
    // Long transactions: never its own, each a minute old at least, none of
    // them a read-only read committed one, the oldest first
    let long = &memory.transactions;
    assert!(long.len() <= 5 && long.iter().all(|t| t.attachment != own[0].id && t.seconds >= 60), "{long:?}");
    assert!(long.iter().all(|t| t.snapshot || !t.read_only), "{long:?}");
    assert!(long.windows(2).all(|w| w[0].seconds >= w[1].seconds), "{long:?}");
    // Idle ones included, it is still there. Only its own are counted: the
    // other tests' statements come and go between two readings.
    assert!(monitor::statements(&conn, false).unwrap().iter().any(|s| s.attachment == own[0].id));
}

/// Ends another attachment and another's statement: only among the
/// fixture's own connections
#[test]
fn another_attachment_is_killed_and_its_statement_cancelled() {
    use fb_core::{Error, ExecuteOptions, TxOptions};
    use fb_meta::monitor;
    let Some(conn) = fixture() else { return };
    let params = ConnectParams::from_env().unwrap();
    let other = Connection::open(&params).unwrap();
    let other_id = other.query("select current_connection from rdb$database", vec![]).unwrap().rows[0][0]
        .as_i64()
        .unwrap();
    let own_id = monitor::attachments(&conn).unwrap().iter().find(|a| a.current).unwrap().id;
    assert_ne!(own_id, other_id);

    // A statement that would run for a long while, cancelled from here
    let runner = std::thread::spawn(move || {
        let tx = other.begin(TxOptions { read_only: true, ..Default::default() }).unwrap();
        let slow = "select count(*) from rdb$fields a, rdb$fields b, rdb$fields c, rdb$fields d";
        let options = ExecuteOptions { plan: false, performance: false };
        let ran = other.execute(tx, slow, vec![], options).and_then(|e| other.fetch(e.cursor.unwrap(), 1));
        (other, ran.is_err())
    });
    let mut cancelled = false;
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let running = monitor::statements(&conn, true).unwrap();
        if let Some(s) = running.iter().find(|s| s.attachment == other_id && s.state == "active") {
            monitor::cancel_statement(&conn, s.id).unwrap();
            cancelled = true;
            break;
        }
    }
    assert!(cancelled, "the other attachment's statement never showed as active");
    let (other, failed) = runner.join().unwrap();
    assert!(failed, "the cancelled statement should have failed");
    // Cancelled, the attachment still answers
    other.query("select 1 from rdb$database", vec![]).unwrap();

    // Killing this connection from itself does nothing
    monitor::kill_attachment(&conn, own_id).unwrap();
    conn.query("select 1 from rdb$database", vec![]).unwrap();

    monitor::kill_attachment(&conn, other_id).unwrap();
    let mut gone = false;
    for _ in 0..50 {
        match other.query("select 1 from rdb$database", vec![]) {
            Err(Error::Server { .. } | Error::Network { .. } | Error::Closed) => {
                gone = true;
                break;
            }
            Err(e) => panic!("{e:?}"),
            Ok(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    assert!(gone, "the killed attachment still answers");
    assert!(!monitor::attachments(&conn).unwrap().iter().any(|a| a.id == other_id));
}

/// Users are the server's, not the database's: created and dropped only
/// on the fixture's server
#[test]
fn users_are_created_changed_and_dropped() {
    use fb_core::{run_script, ScriptOptions};
    use fb_meta::ddl::{script, Context};
    use fb_meta::users::{self, UserChange};
    let Some(conn) = fixture() else { return };
    let ctx = Context::of(conn.info());
    let name = "U_M5_TEST";
    let run = |statements: &[fb_meta::ddl::Statement]| {
        let options = ScriptOptions { stop_on_error: true, auto_ddl: true, atomic: true };
        let never = std::sync::atomic::AtomicBool::new(false);
        let summary =
            run_script(&conn, None, Default::default(), &script(statements), options, &never, |_, _| {}).unwrap();
        assert_eq!(summary.failed, 0, "{}", script(statements));
    };
    let listed = || -> Option<(Option<String>, bool)> {
        if ctx.major >= 3 {
            let all = users::users(&conn).unwrap();
            all.into_iter().find(|u| u.name == name).map(|u| (u.last_name, u.active))
        } else {
            let all = fb_core::service_users(&ConnectParams::from_env().unwrap()).unwrap();
            all.into_iter().find(|u| u.name == name).map(|u| (Some(u.last_name).filter(|l| !l.is_empty()), true))
        }
    };
    if listed().is_some() {
        run(&[users::drop(name, None, &ctx)]);
    }

    let new = UserChange { password: Some("pw-m5-test".into()), last_name: Some("Before".into()), ..Default::default() };
    run(&[users::create(name, &new, &ctx).unwrap()]);
    assert_eq!(listed(), Some((Some("Before".to_string()), true)));

    let change = UserChange { last_name: Some("After".into()), active: Some(false), ..Default::default() };
    run(&[users::alter(name, &change, &ctx).unwrap()]);
    // Only Srp keeps a state: the legacy user manager takes INACTIVE and
    // forgets it, as Firebird 2.5 has nothing to take it
    let stateless = ctx.major < 3
        || users::users(&conn).unwrap().iter().any(|u| u.name == name && u.plugin.as_deref() != Some("Srp"));
    assert_eq!(listed(), Some((Some("After".to_string()), stateless)));

    run(&[users::drop(name, None, &ctx)]);
    assert_eq!(listed(), None);
}

/// Reads only: a diagram is asked of any database
#[test]
fn a_diagram_shows_tables_and_what_joins_them() {
    use fb_meta::diagram::{diagram, MOST};
    let Some(conn) = connect() else { return };
    let whole = diagram(&conn, &[], 0).unwrap();
    assert_eq!(whole.tables.len(), whole.all.len().min(MOST));
    let shown: std::collections::HashSet<&str> = whole.tables.iter().map(|t| t.name.as_str()).collect();
    for r in &whole.references {
        assert!(shown.contains(r.from.as_str()) && shown.contains(r.to.as_str()), "{}", r.name);
        assert_eq!(r.from_columns.len(), r.to_columns.len(), "{}", r.name);
        let from = whole.tables.iter().find(|t| t.name == r.from).unwrap();
        for column in &r.from_columns {
            assert!(from.columns.iter().any(|c| &c.name == column && c.foreign_key), "{}.{column}", r.name);
        }
    }
    assert!(whole.tables.iter().all(|t| !t.columns.is_empty() && t.columns.iter().all(|c| !c.type_name.is_empty())));

    // From one table that references another: itself alone, then with its neighbours
    let Some(r) = whole.references.iter().find(|r| r.from != r.to) else { return };
    let alone = diagram(&conn, std::slice::from_ref(&r.from), 0).unwrap();
    assert_eq!(alone.tables.len(), 1);
    assert!(alone.tables[0].hidden.contains(&r.to), "{:?}", alone.tables[0].hidden.len());
    assert!(alone.references.iter().all(|x| x.from == x.to));
    let near = diagram(&conn, std::slice::from_ref(&r.from), 1).unwrap();
    assert!(near.tables.iter().any(|t| t.name == r.to));
    assert!(near.references.iter().any(|x| x.name == r.name));
}

#[test]
fn the_fixture_diagram_has_its_keys() {
    use fb_meta::diagram::diagram;
    let Some(conn) = fixture() else { return };
    let d = diagram(&conn, &["PEDIDO_ITEM".to_string()], 1).unwrap();
    let names: Vec<&str> = d.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["PEDIDO_ITEM", "PEDIDO"]);
    let item = &d.tables[0];
    let pedido = item.columns.iter().find(|c| c.name == "PEDIDO").unwrap();
    assert!(pedido.primary_key && pedido.foreign_key && pedido.required, "{pedido:?}");
    let fk = d.references.iter().find(|r| r.name == "FK_ITEM_PEDIDO").unwrap();
    assert_eq!((fk.from.as_str(), fk.to.as_str(), fk.to_columns.as_slice()), ("PEDIDO_ITEM", "PEDIDO", &["ID".to_string()][..]));
}

/// Reads the two tables, and tries what it wrote in a transaction that is
/// rolled back: the scripts make the target the source
#[test]
fn two_tables_are_compared_and_the_scripts_close_the_gap() {
    use fb_core::{ExecuteOptions, TxEnd, TxOptions};
    use fb_meta::compare::{compare, DiffKind};
    use std::sync::atomic::AtomicBool;
    let Some(conn) = fixture() else { return };
    let never = AtomicBool::new(false);
    let mut phases = Vec::new();
    let c = compare(&conn, "CMP_SOURCE", &conn, "CMP_TARGET", 1000, &never, |p| phases.push(p.phase)).unwrap();
    assert_eq!(c.key, ["ID"]);
    assert_eq!(c.columns, ["NOME", "VALOR", "DIA", "HORA", "QUANDO", "DOBRO", "OBS"]);
    // Each side's own column, the computed one; before Firebird 4 the
    // weaker digest of blobs too
    let weak = usize::from(conn.info().major < 4);
    assert_eq!(c.notes.len(), 3 + weak, "{:?}", c.notes);
    assert_eq!((c.source_rows, c.target_rows), (5, 5));
    // Row 1 differs in its blob only
    assert_eq!((c.same, c.different, c.only_source, c.only_target), (1, 3, 1, 1));
    assert!(!c.truncated && !c.cancelled);
    assert_eq!(phases, ["details"]);

    assert_eq!(c.deletes, "DELETE FROM CMP_TARGET WHERE ID = 9;\n");
    assert_eq!(
        c.updates,
        "UPDATE CMP_TARGET SET OBS = 'a' WHERE ID = 1;\n\
         UPDATE CMP_TARGET SET NOME = 'it''s' WHERE ID = 2;\n\
         UPDATE CMP_TARGET SET VALOR = NULL, DIA = '2024-03-01', HORA = '23:59:59', QUANDO = '2024-03-01 23:59:59.5' WHERE ID = 3;\n"
    );
    assert_eq!(
        c.inserts,
        "INSERT INTO CMP_TARGET (ID, NOME, VALOR, DIA, HORA, QUANDO) VALUES (4, 'novo', -1.25, '2024-04-04', '04:04:04', '2024-04-04 04:04:04');\n"
    );
    let kinds: Vec<_> = c.rows.iter().map(|r| (r.kind, r.key[0].clone().unwrap(), r.changes.len())).collect();
    assert_eq!(
        kinds,
        [
            (DiffKind::OnlyTarget, "9".to_string(), 0),
            (DiffKind::Different, "1".to_string(), 1),
            (DiffKind::Different, "2".to_string(), 1),
            // DOBRO follows VALOR: told, not set
            (DiffKind::Different, "3".to_string(), 5),
            (DiffKind::OnlySource, "4".to_string(), 7)
        ]
    );
    let obs = c.rows[1].changes.iter().find(|x| x.column == "OBS").unwrap();
    assert_eq!((obs.source.as_deref(), obs.target.as_deref()), (Some("a"), Some("b")));
    let valor = c.rows[3].changes.iter().find(|x| x.column == "VALOR").unwrap();
    assert_eq!((valor.source.as_deref(), valor.target.as_deref()), (None, Some("3.00")));

    let tx = conn.begin(TxOptions::default()).unwrap();
    for statement in [&c.deletes, &c.updates, &c.inserts].iter().flat_map(|s| s.lines()) {
        let sql = statement.trim_end_matches(';');
        conn.execute(tx, sql, vec![], ExecuteOptions { plan: false, performance: false }).unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    let apart = "select count(*) from cmp_source s full join cmp_target t on t.id = s.id \
                 where s.id is null or t.id is null or trim(s.nome) is distinct from t.nome \
                    or s.valor is distinct from t.valor or s.dia is distinct from t.dia \
                    or s.hora is distinct from t.hora or s.quando is distinct from t.quando \
                    or cast(s.obs as varchar(100)) is distinct from cast(t.obs as varchar(100))";
    let left = conn.execute(tx, apart, vec![], ExecuteOptions { plan: false, performance: false }).unwrap();
    let rows = conn.fetch(left.cursor.unwrap(), 10).unwrap().rows;
    conn.end(tx, TxEnd::Rollback).unwrap();
    assert_eq!(rows[0][0].as_i64(), Some(0));

    // Kept short, it says there is more, and still counts it all
    let short = compare(&conn, "CMP_SOURCE", &conn, "CMP_TARGET", 1, &never, |_| {}).unwrap();
    assert!(short.truncated);
    assert_eq!((short.different, short.only_source, short.only_target, short.rows.len()), (3, 1, 1, 1));

    // A table compared with itself has nothing to say
    let own = compare(&conn, "CMP_SOURCE", &conn, "CMP_SOURCE", 1000, &never, |_| {}).unwrap();
    // but that DOBRO is never written
    assert_eq!((own.same, own.rows.len(), own.notes.len()), (5, 0, 1 + weak));

    // Stopped, it says so
    let stop = AtomicBool::new(true);
    assert!(compare(&conn, "CMP_SOURCE", &conn, "CMP_TARGET", 1000, &stop, |_| {}).unwrap().cancelled);
}

/// What a query is built from includes views, and says nothing of what
/// was not asked for
#[test]
fn a_querys_sources_are_tables_and_views() {
    use fb_meta::diagram::{diagram, sources};
    let Some(conn) = connect() else { return };
    let none = sources(&conn, &[]).unwrap();
    assert!(none.tables.is_empty() && none.references.is_empty());
    let tables = diagram(&conn, &["no such table".to_string()], 0).unwrap().all;
    assert!(tables.iter().all(|t| none.all.contains(t)));
    let Some(first) = none.all.first() else { return };
    let one = sources(&conn, &[first.clone(), "no such table".to_string(), first.clone()]).unwrap();
    assert_eq!(one.tables.len(), 1);
    assert!(!one.tables[0].columns.is_empty());
}

/// The server takes what the builder writes: joined, grouped, filtered
/// before and after, sorted and cut short
#[test]
fn a_built_query_runs_on_the_fixture() {
    use fb_meta::diagram::sources;
    use fb_meta::query::{select, Aggregate, JoinKind, QueryColumn, QueryJoin, QuerySpec, QueryTable, Sort};
    let Some(conn) = fixture() else { return };
    let from = sources(&conn, &["PEDIDO_ITEM".to_string(), "V_PEDIDO_TOTAL".to_string(), "PEDIDO".to_string()]).unwrap();
    let names: Vec<&str> = from.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["PEDIDO_ITEM", "V_PEDIDO_TOTAL", "PEDIDO"]);
    assert!(from.all.iter().any(|n| n == "V_TIPOS") && from.all.iter().any(|n| n == "TIPOS"));
    let fk = from.references.iter().find(|r| r.name == "FK_ITEM_PEDIDO").unwrap();

    let table = |name: &str, alias: &str| QueryTable { name: name.into(), alias: alias.into() };
    let column = |table: &str, column: &str| QueryColumn {
        table: table.into(),
        column: column.into(),
        alias: None,
        aggregate: None,
        sort: None,
        filter: None,
        output: true,
    };
    let spec = QuerySpec {
        tables: vec![table("PEDIDO", "P"), table("PEDIDO_ITEM", "PEDIDO_ITEM"), table("PEDIDO", "Outro"), table("V_PEDIDO_TOTAL", "V_PEDIDO_TOTAL")],
        joins: vec![
            QueryJoin {
                kind: JoinKind::Left,
                left: "PEDIDO_ITEM".into(),
                right: "P".into(),
                on: fk.from_columns.iter().cloned().zip(fk.to_columns.iter().cloned()).collect(),
            },
            QueryJoin { kind: JoinKind::Full, left: "P".into(), right: "Outro".into(), on: vec![("ID".into(), "ID".into())] },
        ],
        columns: vec![
            column("P", "ID"),
            QueryColumn { aggregate: Some(Aggregate::Count), alias: Some("itens".into()), sort: Some(Sort::Desc), filter: Some(">= 0".into()), ..column("PEDIDO_ITEM", "ITEM") },
            QueryColumn { aggregate: Some(Aggregate::Sum), ..column("PEDIDO_ITEM", "QTD") },
            QueryColumn { output: false, filter: Some("IS NOT NULL".into()), ..column("Outro", "ID") },
            QueryColumn { output: false, sort: Some(Sort::Asc), ..column("P", "ID") },
        ],
        distinct: true,
        first: Some(3),
    };
    let sql = select(&spec, conn.info().dialect);
    let result = conn.query(&sql, vec![]).unwrap_or_else(|e| panic!("{sql}: {e}"));
    assert!(result.rows.len() <= 3, "{sql}");
    let plain = select(&QuerySpec { tables: vec![table("V_PEDIDO_TOTAL", "V_PEDIDO_TOTAL")], ..Default::default() }, 3);
    conn.query(&plain, vec![]).unwrap();
}

/// What a debugged run was seen to do
#[derive(Default)]
struct Seen {
    /// The line of each statement it was about to run
    lines: Vec<usize>,
    rows: Vec<Vec<Option<String>>>,
    skipped: usize,
    /// Stops the run before this many statements
    stop_at: Option<usize>,
    source: String,
}

impl fb_meta::debug::Watch for Seen {
    fn before(&mut self, at: &std::ops::Range<usize>, _vars: &[fb_meta::debug::Var]) -> bool {
        if self.stop_at == Some(self.lines.len()) {
            return false;
        }
        self.lines.push(self.source[..at.start].matches('\n').count() + 1);
        true
    }
    fn row(&mut self, values: Vec<fb_core::Value>) {
        self.rows.push(values.iter().map(fb_meta::debug::shown).collect());
    }
    fn skipped(&mut self, _at: &std::ops::Range<usize>, _why: &str) {
        self.skipped += 1;
    }
}

/// Runs a body that only reads, in a read-only transaction
fn debugged(conn: &Connection, source: &str, input: Option<&str>, stop_at: Option<usize>) -> (Seen, Vec<fb_meta::debug::Var>, Result<fb_meta::debug::Outcome, fb_meta::debug::Failure>) {
    use fb_core::{Isolation, TxEnd, TxOptions};
    use fb_meta::debug::{input as typed, run, Var, VarKind};
    let body = fb_sql::psql::parse(source).unwrap();
    let tx = conn.begin(TxOptions { isolation: Isolation::Snapshot, read_only: true, ..Default::default() }).unwrap();
    let var = |name: &str, kind, type_text: &str, value| Var { name: name.into(), kind, type_text: type_text.into(), value };
    let vars = vec![
        var("P_IN", VarKind::Input, "VARCHAR(10)", typed(conn, tx, "VARCHAR(10)", input.map(str::to_string)).unwrap()),
        var("R_N", VarKind::Output, "INTEGER", fb_core::Value::Null),
        var("R_T", VarKind::Output, "VARCHAR(100)", fb_core::Value::Null),
    ];
    let mut seen = Seen { source: source.to_string(), stop_at, ..Default::default() };
    let (vars, outcome) = run(conn, tx, source, &body, vars, &mut seen);
    conn.end(tx, TxEnd::Rollback).unwrap();
    (seen, vars, outcome)
}

/// The emulator follows a routine's flow and leaves every value to the
/// server: loops, branches, a cursor, a handler, dynamic SQL
#[test]
fn a_routine_is_debugged_statement_by_statement() {
    use fb_meta::debug::{shown, Outcome};
    let Some(conn) = connect() else { return };
    let source = "declare variable i integer = 0;\n\
declare total double precision = 0;\n\
declare nome varchar(40);\n\
declare d timestamp;\n\
begin\n\
  d = cast('2024-02-29 10:00:00' as timestamp) + 1;\n\
  while (i < 9) do\n\
  begin\n\
    i = i + 1;\n\
    if (mod(i, 2) = 0) then continue;\n\
    total = total + i * 1.5; -- a comment the server must not swallow the rest for\n\
    if (i = 5) then leave;\n\
  end\n\
  for select first 3 r.rdb$relation_id, trim(r.rdb$relation_name) from rdb$relations r\n\
      where r.rdb$relation_id < :i + 10 order by 1 into :i, :nome do\n\
  begin\n\
    r_n = i;\n\
    r_t = nome || '!';\n\
    suspend;\n\
  end\n\
  select count(*) from rdb$database where 1 = :i - :i + 1 into :i;\n\
  begin\n\
    execute statement 'select 1 from rdb$no_such_table' into :i;\n\
    r_t = 'not here';\n\
  when any do\n\
    r_t = 'caught';\n\
  end\n\
  execute statement 'select 7 from rdb$database' into :r_n;\n\
  post_event 'nobody listens';\n\
  r_t = r_t || ' ' || row_count || ' ' || coalesce(p_in, '?') || (select count(*) from rdb$database where 7 = :r_n);\n\
  suspend;\n\
  exit;\n\
  r_n = -1;\n\
end";
    let (seen, vars, outcome) = debugged(&conn, source, Some("in"), None);
    assert_eq!(outcome, Ok(Outcome::Finished), "{:?}", seen.lines);
    let value = |name: &str| shown(&vars.iter().find(|v| v.name == name).unwrap().value);
    assert_eq!(value("TOTAL").unwrap().parse::<f64>().unwrap(), 13.5);
    assert_eq!(value("I").as_deref(), Some("1"));
    assert!(value("D").unwrap().starts_with("2024-03-01 10:00:00"), "{:?}", value("D"));
    assert_eq!(value("R_N").as_deref(), Some("7"));
    assert_eq!(seen.rows.len(), 4);
    let ids: Vec<i64> = seen.rows[..3].iter().map(|r| r[0].as_ref().unwrap().parse().unwrap()).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{ids:?}");
    assert!(seen.rows[..3].iter().all(|r| r[1].as_ref().is_some_and(|t| t.ends_with('!') && t.len() > 1)));
    assert_eq!(seen.rows[3], [Some("7".to_string()), Some("caught 1 in1".to_string())]);
    assert_eq!(seen.skipped, 1);
    // The loop's head is seen each turn; what is after EXIT never is
    assert_eq!(seen.lines.iter().filter(|&&l| l == 7).count(), 5);
    assert!(seen.lines.contains(&26) && !seen.lines.contains(&24) && !seen.lines.contains(&33));

    // Stopped, it says so, and has done only what came before
    let (seen, vars, outcome) = debugged(&conn, source, None, Some(3));
    assert_eq!(outcome, Ok(Outcome::Stopped));
    assert_eq!(seen.lines, [6, 7, 9]);
    assert_eq!(shown(&vars.iter().find(|v| v.name == "I").unwrap().value).as_deref(), Some("1"));
    assert_eq!(shown(&vars.iter().find(|v| v.name == "TOTAL").unwrap().value).unwrap().parse::<f64>().unwrap(), 0.0);

    // What fails says where, and what cannot be run says so
    let (_, _, outcome) = debugged(&conn, "begin\n  r_n = 1;\n  r_n = 1 / (r_n - 1);\nend", None, None);
    let failure = outcome.unwrap_err();
    assert_eq!(failure.at, 19..39, "{}", failure.message);
    let (_, _, outcome) = debugged(&conn, "begin\n  begin\n    exception no_such_exception;\n  when exception other do r_n = 1;\n  end\nend", None, None);
    assert!(outcome.unwrap_err().message.contains("NO_SUCH_EXCEPTION"));
    let (_, vars, outcome) = debugged(&conn, "begin\n  r_n = 1;\n  open c;\nend", None, None);
    assert!(outcome.unwrap_err().message.contains("cannot run"));
    assert_eq!(shown(&vars[1].value).as_deref(), Some("1"));
    let (seen, _, outcome) = debugged(&conn, "begin\n  select rdb$relation_id from rdb$relations into :r_n;\nend", None, None);
    assert_eq!(outcome.unwrap_err().message, "multiple rows in singleton select", "{:?}", seen.lines);
}

/// The fixture's routines debugged give what the server gives running
/// them, and a run that writes can be undone to a handler's savepoint
#[test]
fn the_fixtures_routines_debug_to_what_they_return() {
    use fb_core::{TxEnd, TxOptions};
    use fb_meta::debug::{input, run, shown, target, Outcome, VarKind};
    let Some(conn) = fixture() else { return };
    let debug = |kind, name: &str, inputs: &[Option<&str>]| {
        let mut routine = target(&conn, kind, name).unwrap();
        let body = fb_sql::psql::parse(&routine.source).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(body.unsupported().is_empty());
        let tx = conn.begin(TxOptions::default()).unwrap();
        for (var, text) in routine.vars.iter_mut().filter(|v| v.kind == VarKind::Input).zip(inputs) {
            var.value = input(&conn, tx, &var.type_text, text.map(str::to_string)).unwrap();
        }
        let mut seen = Seen { source: routine.source.clone(), ..Default::default() };
        let (_, outcome) = run(&conn, tx, &routine.source, &body, routine.vars, &mut seen);
        conn.end(tx, TxEnd::Rollback).unwrap();
        (seen.rows, outcome)
    };
    let served = |sql: &str| -> Vec<Vec<Option<String>>> {
        conn.query(sql, vec![]).unwrap().rows.iter().map(|r| r.iter().map(shown).collect()).collect()
    };

    let (rows, outcome) = debug(ObjectKind::Procedure, "P_FIXTURE", &[Some("5")]);
    assert_eq!(outcome, Ok(Outcome::Finished));
    assert_eq!(rows, served("select r_id, r_txt from p_fixture(5)"));
    // Which calls P_EVEN, which calls it back: those run on the server
    let (rows, _) = debug(ObjectKind::Procedure, "P_ODD", &[Some("3")]);
    assert_eq!(rows, served("select r from p_odd(3)"));
    let (rows, outcome) = debug(ObjectKind::Procedure, "P_PEDIDO_TOTAL", &[Some("-1"), Some("0")]);
    assert_eq!((rows, outcome), (vec![vec![None]], Ok(Outcome::Finished)));
    assert!(target(&conn, ObjectKind::Table, "PEDIDO").is_err());

    // A handler undoes its block, and only its block
    let source = "declare n integer;\nbegin\n  insert into cmp_target (id, nome) values (7001, 'kept') returning id into :n;\n  \
                  update cmp_target set nome = 'kept too' where id = :n;\n  n = row_count;\n  begin\n    insert into cmp_target (id, nome) values (7002, 'undone');\n    \
                  insert into cmp_target (id) values (7001);\n  when any do\n    n = n + 10;\n  end\n  \
                  for select id, nome from cmp_target where id >= 7001 order by id into :r_id, :r_txt do suspend;\n  r_id = n;\n  suspend;\nend";
    let mut routine = target(&conn, ObjectKind::Procedure, "P_FIXTURE").unwrap();
    routine.vars.retain(|v| v.kind == VarKind::Output);
    let body = fb_sql::psql::parse(source).unwrap();
    let tx = conn.begin(TxOptions::default()).unwrap();
    let mut seen = Seen { source: source.to_string(), ..Default::default() };
    let (_, outcome) = run(&conn, tx, source, &body, routine.vars, &mut seen);
    conn.end(tx, TxEnd::Rollback).unwrap();
    assert_eq!(outcome, Ok(Outcome::Finished));
    let text = |s: &str| Some(s.to_string());
    assert_eq!(seen.rows, [[text("7001"), text("kept too")], [text("11"), text("kept too")]]);
    assert!(served("select id from cmp_target where id >= 7001").is_empty());
}

/// The profiler of Firebird 5 measures what its attachment runs, writes it
/// down when it finishes, and forgets it when told to. It writes to the
/// database: only against the fixture.
#[test]
fn fixture_the_profiler_measures_lines_and_plans() {
    use fb_meta::profiler;
    let Some(conn) = fixture() else { return };
    if conn.info().major < 5 {
        return;
    }
    let id = profiler::start(&conn, "live test").unwrap();
    assert!(id > 0);
    conn.query("select count(*) from rdb$relations r join rdb$fields f on f.rdb$field_name = r.rdb$relation_name", vec![])
        .unwrap();
    conn.query(
        "execute block returns (n integer) as\n\
         declare i integer = 0;\n\
         begin\n\
           while (i < 100) do\n\
             i = i + 1;\n\
           n = i;\n\
           suspend;\n\
         end",
        vec![],
    )
    .unwrap();
    profiler::finish(&conn).unwrap();

    assert!(profiler::sessions(&conn).unwrap().iter().any(|s| s.id == id && s.finished.is_some()));
    let profile = profiler::report(&conn, id).unwrap().expect("the session written down");
    assert_eq!(profile.session.description.as_deref(), Some("live test"));
    let block = profile
        .statements
        .iter()
        .find(|s| s.sql.as_deref().is_some_and(|sql| sql.contains("while (i < 100)")))
        .expect("the block among the statements");
    assert!(block.runs >= 1 && block.total > 0, "{block:?}");
    // The loop's body ran a hundred times
    assert!(profile.lines.iter().any(|l| l.statement == block.id && l.count >= 100), "{:?}", profile.lines);
    let join = profile
        .statements
        .iter()
        .find(|s| s.sql.as_deref().is_some_and(|sql| sql.contains("join rdb$fields")))
        .expect("the join among the statements");
    assert!(profile.sources.iter().any(|s| s.statement == join.id && s.access_path.is_some()), "{:?}", profile.sources);

    profiler::delete(&conn, id).unwrap();
    assert_eq!(profiler::report(&conn, id).unwrap(), None);
}

/// Reads only: any table's rows script as INSERT statements, and a script
/// stops at the size asked
#[test]
fn rows_script_as_inserts() {
    use std::sync::atomic::AtomicBool;
    let Some(conn) = connect() else { return };
    let never = AtomicBool::new(false);
    for object in sample(&objects(&conn, ObjectKind::Table).unwrap(), 12) {
        let mut out = Vec::new();
        let done = fb_meta::inserts::inserts(&conn, &object.name, None, &mut out, Some(16 * 1024), &never).unwrap();
        let script = String::from_utf8(out).unwrap();
        // A text with a line break in it takes more than a line
        let statements = fb_sql::split(&script);
        assert_eq!(statements.len() as u64, done.rows);
        assert!(statements.iter().all(|s| script[s.range.clone()].starts_with("INSERT INTO ")));
        assert!(!done.truncated || script.len() < 64 * 1024);
    }
}

/// The fixture's rows, deleted and put back by their script, are what they
/// were: every type, blobs too. Rolled back.
#[test]
fn the_fixtures_rows_come_back_from_their_inserts() {
    use fb_core::{ExecuteOptions, TxEnd, TxOptions, Value};
    use fb_meta::data::Assign;
    use std::sync::atomic::AtomicBool;
    let Some(conn) = fixture() else { return };
    let never = AtomicBool::new(false);
    let script = |row: Option<&[Assign]>| {
        let mut out = Vec::new();
        fb_meta::inserts::inserts(&conn, "TIPOS", row, &mut out, None, &never).unwrap();
        String::from_utf8(out).unwrap()
    };
    let all = script(None);
    let one = script(Some(&[Assign { column: "ID".into(), value: Some("1".into()) }]));
    assert_eq!(fb_sql::split(&one).len(), 1, "{one}");
    assert!(all.contains(one.trim_end()));

    let tx = conn.begin(TxOptions::default()).unwrap();
    let run = |sql: &str| conn.execute(tx, sql, vec![], ExecuteOptions::default()).unwrap();
    let read = || -> Vec<Vec<Value>> {
        let sql = "select t.*, hash(c_blob_text), hash(c_blob_bin) from tipos t order by id";
        let cursor = run(sql).cursor.unwrap();
        let rows = conn.fetch(cursor, 1000).unwrap().rows;
        // The blobs are compared by their hashes: their ids are new
        rows.into_iter().map(|r| r.into_iter().filter(|v| !matches!(v, Value::BlobRef { .. })).collect()).collect()
    };
    let before = read();
    assert!(!before.is_empty());
    run("delete from tipos");
    for statement in fb_sql::split(&all) {
        run(&all[statement.range]);
    }
    assert_eq!(read(), before);
    conn.end(tx, TxEnd::Rollback).unwrap();
}
