# PostgreSQL — feasibility study

Status: **study, not a plan.** Written on 2026-11-19 and parked by decision:
PostgreSQL comes after the Firebird side is complete (`PLAN.md` §8, *Engines*).
Sizes below were re-measured at 0.8.2 (2026-12-08). When the work starts, it
becomes a milestone in `PLAN.md` with the engine interface designed before any
code, and this document becomes its starting point.

The question was: what would it take to support PostgreSQL to the same depth as
Firebird, activity monitor included, and could the agent migrate a database
between the two?

---

## 1. Where the code stands

| Part | Lines | Engine |
|---|---|---|
| `crates/fb-core`, `fb-meta`, `fb-sql` | ~18,300 | Firebird only |
| `crates/fb-wire`, `fb-wire-core` | ~11,000 | Firebird wire protocol, vendored |
| `src-tauri/src` | ~11,900 | mixed |
| `ui/src` | ~20,900 | engine-neutral by design |

- The commands and the UI already speak engine-neutral data (values, result
  sets, errors, the explorer as kinds-with-counts), as M1 set out.
- **Against that:** `registry::Engine` has a single variant, `Firebird`, and
  about 18 backend modules call `fb_core` / `fb_meta` / `fb_sql` directly. The
  heaviest are `agent/tools.rs`, `trace.rs`, `executive.rs`, `admin.rs`,
  `objects.rs`, `editor.rs` and `changes.rs`.

## 2. What is easier than Firebird was

- **The driver.** `tokio-postgres` is mature; there is no protocol to
  implement, as there was with `fb-wire`.
- **Object DDL.** PostgreSQL produces most of it itself: `pg_get_viewdef`,
  `pg_get_functiondef`, `pg_get_triggerdef`, `pg_get_constraintdef`,
  `pg_get_indexdef`.

## 3. The work, by area

| Area | Effort | What it involves |
|---|---|---|
| Engine boundary in the backend | Large | A common interface for connection, transaction, execution, metadata and services, and moving the ~18 modules onto it. Comes first: everything else depends on it. |
| Connection, SQL editor, grid | Medium | An error aborts the whole transaction until rollback, so the editor needs savepoints around each statement. The plan comes from `EXPLAIN (ANALYZE, BUFFERS)`. Many new types: arrays, `json`/`jsonb`, `uuid`, `inet`, `interval`, `timestamptz`, `bytea`, enums. |
| Metadata and explorer | Medium–large | Read from `pg_catalog`. **Schemas** become a new level in the tree. New object kinds: materialized views, extensions, types, enums, partitions. |
| SQL dialect | Medium | The lexer needs `$$…$$` (and `$tag$`), `E'…'` and `::`. No `SET TERM` for splitting. Statement classification, a PL/pgSQL formatter, schema-aware autocomplete. |
| Structure editing by form | Large | Every object kind has different `ALTER`s. Probably the largest UI block. |
| Script Executive | Medium | `psql` meta-commands (`\i`, `\connect`, `\set`) in place of `INPUT`, `CONNECT`, `SET TERM`. |
| Administration | Medium | Backup and restore need the `pg_dump` / `pg_restore` binaries; there is no service API over the network. `VACUUM`, `ANALYZE`, `REINDEX` take the place of sweep and validation. Users become roles. The server log needs superuser. |
| Diagram, query builder, comparison | Small–medium | Mostly metadata; cheap once metadata exists. |
| Agent (MCP) | Small | The tools are already neutral. Row counting has to handle `UPDATE … FROM` and `DELETE … USING`. |
| Tests and CI | Medium | A docker fixture for several versions (PostgreSQL 13 to 17) and live tests, as the Firebird ones have. |

## 4. Where exact parity is not possible

**Activity monitor.** PostgreSQL has no trace session. Over the network:

- who is connected, the locks and what is running now, from `pg_stat_activity`
  and `pg_locks`;
- aggregate statistics per statement from `pg_stat_statements`, an extension
  that must be installed on the server.

So the monitor shows averages, totals and current state. "Every event, nested
under its caller" exists only with `auto_explain` and the server log configured
and read from there. The charts, the most-expensive-statements ranking, killing a
session (`pg_terminate_backend`) and cancelling a statement (`pg_cancel_backend`)
all work.

**Debugger.** Today's debugger emulates PSQL. For PL/pgSQL there are two ways: a
new emulator the size of the current one, or the `pldebugger` extension on the
server. Last, or out of the first version.

## 5. Estimate

At this project's pace (sessions with an agent):

- **Phase 1 (~40%):** engine boundary, connection, editor, grid, explorer,
  metadata, autocomplete, agent. A useful N Studio for PostgreSQL. 4–5 days.
- **Phase 2:** structure editing, Script Executive, administration, diagram,
  query builder, comparison. Another 4–5 days.
- **Phase 3:** the activity monitor as in §4 (2–3 days) and, if it is worth it,
  the debugger (2–3 days).

About **10 to 15 days of sessions** for the parity that is possible. Uncertainty
is high: the engine boundary may uncover coupling these counts do not show. One
person without an agent would take several months.

## 6. Migrating between Firebird and PostgreSQL with the agent

Possible, with one division set by the rule that the agent sees metadata, never
data: **the agent handles structure and code, N Studio moves the rows.**

**The agent (metadata only):**
- Translates the structure — tables, domains, keys, indexes, dependencies — into
  the other engine's DDL, in dependency order. For example: generator →
  sequence or identity; `BLOB SUB_TYPE TEXT` → `text`; `COMPUTED BY` →
  generated column; unquoted names upper case in Firebird, lower case in
  PostgreSQL.
- Translates procedures and triggers, PSQL ↔ PL/pgSQL. In PostgreSQL a trigger
  calls a separate function; `EXECUTE BLOCK` becomes `DO`; `EXCEPTION` becomes
  `RAISE`; `FIRST/SKIP` and `ROWS` become `LIMIT/OFFSET`. This part most needs a
  person's review: the semantics differ in the details.
- Plans and explains: points out what has no equivalent and proposes a way
  before anything runs.

**The app (to be built):**
- **Data copy.** Rows cannot pass through the agent. A tool such as
  `copy_table` with a column mapping, reading from the source and writing to the
  target in batches. The agent builds the mapping, the user approves it, and the
  agent receives only progress and counts.
- **Verification.** Per table, on both sides: row count, sums of numeric
  columns and a hash of the rows. The agent compares the figures and names the
  table that diverged.
- **Execution.** Structure scripts go to the Script Executive for the user to
  run, as today.

**The hard parts, regardless of the agent:**
- **Firebird → PostgreSQL** is the easier direction. Care with charsets
  (`WIN1252` → `UTF8`), dialect 1 (dates and numerics behave differently),
  external UDFs (no equivalent) and Firebird 3+ packages (would become schemas).
- **PostgreSQL → Firebird** is harder: arrays, `jsonb`, enums, multiple schemas,
  partial indexes and table inheritance have no direct counterpart, and before
  Firebird 4 names are limited to 31 characters. The agent can propose
  alternatives; some modelling decisions stay with the user.
