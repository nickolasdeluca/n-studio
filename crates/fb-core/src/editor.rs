//! What an SQL editor works with: its own transaction, statements run in it,
//! cursors fetched a page at a time, and what each statement cost.

use rsfbclient_core::{
    ibase, StmtType, TrDataAccessMode, TrIsolationLevel, TrLockResolution, TrRecordVersion, TransactionConfiguration,
};
use rsfbclient_rust::{ColumnDesc, DatabaseCounters, RecordCounts};

use db_types::{
    ColumnInfo, ColumnKind, Isolation, LockWait, Performance, Records, StatementType, TablePerformance, TxOptions,
};

/// An output column as the driver describes it
pub(crate) fn describe(c: &ColumnDesc, dialect: u32) -> ColumnInfo {
    let (type_name, kind) = type_of(c, dialect);
    ColumnInfo {
        name: c.alias_name.clone(),
        field: c.field_name.clone(),
        relation: c.relation_name.clone(),
        type_name,
        kind,
        nullable: c.nullable,
    }
}

fn type_of(c: &ColumnDesc, dialect: u32) -> (String, ColumnKind) {
    use ColumnKind::*;
    let scaled = |base: &str, precision: u32| -> (String, ColumnKind) {
        match c.scale {
            0 if c.subtype == 0 => (base.to_string(), Integer),
            0 => (format!("{}({precision})", decimal_name(c.subtype)), Decimal),
            s => (format!("{}({precision},{})", decimal_name(c.subtype), -s), Decimal),
        }
    };
    match c.sqltype as u32 {
        ibase::SQL_SHORT => scaled("SMALLINT", 4),
        ibase::SQL_LONG => scaled("INTEGER", 9),
        ibase::SQL_INT64 => scaled("BIGINT", 18),
        ibase::SQL_INT128 => scaled("INT128", 38),
        ibase::SQL_FLOAT => ("FLOAT".into(), Float),
        // Dialect 1 calls a DOUBLE with a scale NUMERIC too
        ibase::SQL_DOUBLE if c.scale != 0 && dialect == 1 => (format!("NUMERIC(15,{})", -c.scale), Float),
        ibase::SQL_DOUBLE => ("DOUBLE PRECISION".into(), Float),
        ibase::SQL_DEC16 => ("DECFLOAT(16)".into(), Decimal),
        ibase::SQL_DEC34 => ("DECFLOAT(34)".into(), Decimal),
        ibase::SQL_TEXT => (format!("CHAR({})", chars(c)), Text),
        ibase::SQL_VARYING => (format!("VARCHAR({})", chars(c)), Text),
        ibase::SQL_TYPE_DATE => ("DATE".into(), Date),
        ibase::SQL_TYPE_TIME => ("TIME".into(), Time),
        // In dialect 1 a DATE is a timestamp
        ibase::SQL_TIMESTAMP if dialect == 1 => ("DATE".into(), Timestamp),
        ibase::SQL_TIMESTAMP => ("TIMESTAMP".into(), Timestamp),
        ibase::SQL_TIME_TZ | ibase::SQL_TIME_TZ_EX => ("TIME WITH TIME ZONE".into(), Text),
        ibase::SQL_TIMESTAMP_TZ | ibase::SQL_TIMESTAMP_TZ_EX => ("TIMESTAMP WITH TIME ZONE".into(), Text),
        ibase::SQL_BOOLEAN => ("BOOLEAN".into(), Boolean),
        ibase::SQL_BLOB if c.subtype == 1 => ("BLOB SUB_TYPE TEXT".into(), TextBlob),
        ibase::SQL_BLOB => (format!("BLOB SUB_TYPE {}", c.subtype), Blob),
        ibase::SQL_NULL => ("NULL".into(), Other),
        t => (format!("type {t}"), Other),
    }
}

/// A scaled integer's subtype says how it was declared
fn decimal_name(subtype: i16) -> &'static str {
    if subtype == 2 {
        "DECIMAL"
    } else {
        "NUMERIC"
    }
}

/// A text column's length in characters: the server sends bytes, and the
/// subtype carries the character set
fn chars(c: &ColumnDesc) -> i64 {
    let bytes_per_char = match c.subtype & 0xff {
        3 => 3,                         // UNICODE_FSS
        4 => 4,                         // UTF8
        5 | 6 | 44 | 56 | 57 | 64 => 2, // SJIS, EUCJ, KSC, GB, BIG5, …
        _ => 1,
    };
    c.length as i64 / bytes_per_char
}

/// A transaction as the driver opens it; PostgreSQL's levels are refused

pub(crate) fn tx_config(o: TxOptions) -> crate::Result<TransactionConfiguration> {
    Ok(TransactionConfiguration {
        data_access: if o.read_only { TrDataAccessMode::ReadOnly } else { TrDataAccessMode::ReadWrite },
        isolation: match o.isolation {
            Isolation::ReadCommitted => TrIsolationLevel::ReadCommited(TrRecordVersion::RecordVersion),
            Isolation::ReadCommittedNoRecVersion => {
                TrIsolationLevel::ReadCommited(TrRecordVersion::NoRecordVersion)
            }
            Isolation::Snapshot => TrIsolationLevel::Concurrency,
            Isolation::SnapshotTableStability => TrIsolationLevel::Consistency,
            Isolation::RepeatableRead | Isolation::Serializable => {
                return Err(crate::Error::Client {
                    message: "Firebird has no such isolation level: pick Read Committed or Snapshot.".into(),
                })
            }
        },
        lock_resolution: match o.lock_wait {
            LockWait::Wait => TrLockResolution::Wait(None),
            LockWait::NoWait => TrLockResolution::NoWait,
            LockWait::Timeout { seconds } => TrLockResolution::Wait(Some(seconds)),
        },
    })
}

pub(crate) fn statement_type(t: StmtType) -> StatementType {
    match t {
        StmtType::Select => StatementType::Select,
        StmtType::SelectForUpd => StatementType::SelectForUpdate,
        StmtType::Insert => StatementType::Insert,
        StmtType::Update => StatementType::Update,
        StmtType::Delete => StatementType::Delete,
        StmtType::Ddl => StatementType::Ddl,
        StmtType::ExecProcedure => StatementType::ExecProcedure,
        StmtType::SetGenerator => StatementType::SetGenerator,
        StmtType::Savepoint => StatementType::Savepoint,
        StmtType::Commit => StatementType::Commit,
        StmtType::Rollback => StatementType::Rollback,
        StmtType::StartTrans => StatementType::StartTransaction,
        _ => StatementType::Other,
    }
}

pub(crate) fn records(r: RecordCounts) -> Records {
    Records { selected: r.selected, inserted: r.inserted, updated: r.updated, deleted: r.deleted }
}

/// The counters' difference, as Performance Analysis shows it

pub(crate) fn performance_between(
    before: &DatabaseCounters,
    after: &DatabaseCounters,
    table_name: impl Fn(u16) -> String,
) -> Performance {
    let d = after.since(before);
    let mut tables: Vec<TablePerformance> = d
        .tables
        .iter()
        .map(|(id, t)| TablePerformance {
            table: table_name(*id),
            indexed_reads: t.idx_reads,
            non_indexed_reads: t.seq_reads,
            inserts: t.inserts,
            updates: t.updates,
            deletes: t.deletes,
            backouts: t.backouts,
            purges: t.purges,
            expunges: t.expunges,
        })
        .filter(|t| {
            t.indexed_reads
                + t.non_indexed_reads
                + t.inserts
                + t.updates
                + t.deletes
                + t.backouts
                + t.purges
                + t.expunges
                != 0
        })
        .collect();
    tables.sort_by(|a, b| a.table.cmp(&b.table));
    Performance {
        reads: d.reads,
        writes: d.writes,
        fetches: d.fetches,
        marks: d.marks,
        // Memory is a level, not a counter: the latest reading
        current_memory: after.current_memory,
        max_memory: after.max_memory,
        buffers: after.num_buffers,
        page_size: after.page_size,
        tables,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_isolation_levels_are_refused() {
        for isolation in [Isolation::RepeatableRead, Isolation::Serializable] {
            assert!(tx_config(TxOptions { isolation, ..Default::default() }).is_err());
        }
        assert!(tx_config(TxOptions::default()).is_ok());
    }

    fn col(sqltype: u32, subtype: i16, scale: i16, length: i16) -> ColumnDesc {
        ColumnDesc {
            sqltype: sqltype as i16,
            subtype,
            scale,
            length,
            nullable: true,
            field_name: String::new(),
            relation_name: String::new(),
            owner_name: String::new(),
            alias_name: "X".into(),
        }
    }

    #[test]
    fn declared_types_read_back() {
        let t = |c: ColumnDesc| describe(&c, 3).type_name;
        assert_eq!(t(col(ibase::SQL_INT64, 1, -4, 8)), "NUMERIC(18,4)");
        assert_eq!(t(col(ibase::SQL_LONG, 2, -2, 4)), "DECIMAL(9,2)");
        assert_eq!(t(col(ibase::SQL_LONG, 0, 0, 4)), "INTEGER");
        assert_eq!(t(col(ibase::SQL_VARYING, 4, 0, 240)), "VARCHAR(60)");
        assert_eq!(t(col(ibase::SQL_TEXT, 52, 0, 10)), "CHAR(10)");
        assert_eq!(t(col(ibase::SQL_BLOB, 1, 0, 8)), "BLOB SUB_TYPE TEXT");
        assert_eq!(t(col(ibase::SQL_DEC34, 0, 0, 16)), "DECFLOAT(34)");
        assert_eq!(describe(&col(ibase::SQL_TIMESTAMP, 0, 0, 8), 1).type_name, "DATE");
    }

    #[test]
    fn options_serialize_for_the_ui() {
        let o =
            TxOptions { isolation: Isolation::Snapshot, read_only: true, lock_wait: LockWait::Timeout { seconds: 5 } };
        assert_eq!(
            serde_json::to_string(&o).unwrap(),
            r#"{"isolation":"snapshot","readOnly":true,"lockWait":{"mode":"timeout","seconds":5}}"#
        );
    }
}
