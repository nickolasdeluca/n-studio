// The backend's commands, typed. Rust owns connections and metadata; this is
// the only place the UI talks to it.
import { invoke } from "@tauri-apps/api/core";

export type Dialect = "1" | "3";
export type Auth = "srp" | "legacy";

export interface FirebirdRegistration {
  engine: "firebird";
  /** Empty until saved */
  id: string;
  name: string;
  /** The explorer's folders it is under, outermost first; none is the top */
  folder: string[];
  savePassword: boolean;
  host: string;
  port: number;
  database: string;
  user: string;
  role: string;
  charset: string;
  dialect: Dialect;
  auth: Auth;
}

/** libpq's: whether the connection is encrypted, and the certificate checked */
export type SslMode = "disable" | "prefer" | "require" | "verify-full";

export interface PostgresRegistration {
  engine: "postgres";
  id: string;
  name: string;
  folder: string[];
  savePassword: boolean;
  host: string;
  port: number;
  /** The database's name on the server */
  database: string;
  user: string;
  sslMode: SslMode;
}

/** One per engine */
export type Registration = FirebirdRegistration | PostgresRegistration;

/** What a connection's engine can do; the UI hides what it cannot */
export interface Capabilities {
  /** A trace of the server, and what it is doing now */
  activityMonitor: boolean;
  /** Backup, restore, validation, statistics, users, shutdown */
  services: boolean;
  debugger: boolean;
  /** Commit and rollback that keep the transaction open */
  retaining: boolean;
}

/** A connected registration's server, in its engine's own terms */
export type ServerInfo = FirebirdServer | PostgresServer;

export interface FirebirdServer {
  engine: "firebird";
  capabilities: Capabilities;
  engine_version: string;
  major: number;
  minor: number;
  ods_major: number;
  ods_minor: number;
  page_size: number;
  dialect: number;
  charset: string;
}

export interface PostgresServer {
  engine: "postgres";
  capabilities: Capabilities;
  engine_version: string;
  major: number;
  minor: number;
  database: string;
  user: string;
  encoding: string;
}

export type RegistrationView = Registration & { server: ServerInfo | null };

/** An object kind, as the backend names it: "table", "view", … */
export type ObjectKind = string;

export interface TreeKind {
  kind: ObjectKind;
  label: string;
  /** One of the kind: "Table" */
  singular: string;
  count: number;
  /** The PostgreSQL schema it is in; none for what the database itself
   *  holds, and on Firebird */
  schema?: string;
}

export interface DbObject {
  /** What names it to the server and its viewer: on PostgreSQL with its
   *  schema, `sales."order"` */
  name: string;
  parent: string | null;
  description: string | null;
  /** What to show where its schema is already said: `order` */
  label?: string;
}

export interface AppError {
  kind:
    | "server"
    | "network"
    | "connection"
    | "password_required"
    | "not_connected"
    | "not_found"
    | "invalid"
    | "storage"
    | "keychain";
  message?: string;
  sqlcode?: number;
  registration?: string;
}

export function isAppError(e: unknown): e is AppError {
  return typeof e === "object" && e !== null && "kind" in e;
}

export function errorText(e: unknown): string {
  if (isAppError(e)) {
    if (e.kind === "password_required") return `Enter the password for ${e.registration}.`;
    return e.message ?? e.kind;
  }
  return e instanceof Error ? e.message : String(e);
}

// The SQL editor

/** Firebird's levels, as IBExpert names them, and PostgreSQL's; each engine
 *  takes only its own */
export type Isolation =
  | "read_committed"
  | "read_committed_no_rec_version"
  | "snapshot"
  | "snapshot_table_stability"
  | "repeatable_read"
  | "serializable";
export type LockWait = { mode: "wait" } | { mode: "no_wait" } | { mode: "timeout"; seconds: number };

export interface TxOptions {
  isolation: Isolation;
  readOnly: boolean;
  lockWait: LockWait;
}

export type TxEnd = "commit" | "commit_retaining" | "rollback" | "rollback_retaining";

export type StatementType =
  | "select"
  | "select_for_update"
  | "insert"
  | "update"
  | "delete"
  | "ddl"
  | "exec_procedure"
  | "set_generator"
  | "savepoint"
  | "commit"
  | "rollback"
  | "start_transaction"
  | "other";

export type ColumnKind =
  | "integer"
  | "decimal"
  | "float"
  | "text"
  | "date"
  | "time"
  | "timestamp"
  | "boolean"
  | "text_blob"
  | "blob"
  | "other";

export interface ColumnInfo {
  name: string;
  field: string;
  relation: string;
  typeName: string;
  kind: ColumnKind;
  nullable: boolean;
}

export interface Records {
  selected: number;
  inserted: number;
  updated: number;
  deleted: number;
}

export interface TablePerformance {
  table: string;
  indexedReads: number;
  nonIndexedReads: number;
  inserts: number;
  updates: number;
  deletes: number;
  backouts: number;
  purges: number;
  expunges: number;
}

export interface Performance {
  reads: number;
  writes: number;
  fetches: number;
  marks: number;
  currentMemory: number;
  maxMemory: number;
  buffers: number;
  pageSize: number;
  tables: TablePerformance[];
}

/** A cell as the grid shows it; null is SQL NULL */
export type Cell = string | null;

/** A select's rows, held by the backend */
/** What a column of a result adds up to, over every row; what does not
 *  apply to its kind is null */
export interface ColumnSummary {
  count: number;
  distinct: number | null;
  min: string | null;
  max: string | null;
  sum: string | null;
  avg: string | null;
  /** The sum is past 38 digits */
  overflow: boolean;
}

export interface ResultView {
  id: number;
  /** Fetched so far */
  rows: number;
  eof: boolean;
  /** The transaction ended before the rows ran out */
  endedEarly: boolean;
  fetchMs: number;
  performance: Performance | null;
  /** How the rows are sorted; `null` is fetch order */
  sort: Sort | null;
}

export interface Sort {
  column: number;
  descending: boolean;
}

export interface ExportOptions {
  delimiter: string;
  header: boolean;
  bom: boolean;
}

export interface ExportSummary {
  rows: number;
  /** The transaction had ended: blob columns hold their markers */
  blobsUnread: boolean;
}

export interface Executed {
  statementType: StatementType;
  columns: ColumnInfo[];
  result: ResultView | null;
  /** An EXECUTE PROCEDURE's output row */
  rows: Cell[][];
  records: Records;
  plan: string | null;
  explainedPlan: string | null;
  prepareMs: number;
  executeMs: number;
  ended: TxEnd | null;
  performance: Performance | null;
}

/** A blob cell's content, read on demand */
export interface BlobView {
  text: string | null;
  /** Any other blob's bytes, in base64 */
  data: string | null;
  size: number;
  complete: boolean;
}

export type FormatCase = "upper" | "lower" | "keep";
export type FormatLists = "one_per_line" | "wrap";

/** The code formatter's style: what `formatter.json` and a shared style
 *  file hold */
export interface FormatStyle {
  keywords: FormatCase;
  identifiers: FormatCase;
  indent: number;
  rightMargin: number;
  selectList: FormatLists;
  definitions: FormatLists;
  breakConditions: boolean;
  breakJoinOn: boolean;
  spaceAfterComma: boolean;
  spaceInsideBrackets: boolean;
  inlineSubquery: number;
}

/** What an IBExpert User Database has to bring over */
export interface IbexpertFound {
  databases: {
    /** Not saved yet, under the folders IBExpert's explorer has it in */
    registration: FirebirdRegistration;
    /** The same server, port and database are registered here already */
    registered: boolean;
    /** IBExpert's character set, when this app cannot connect with it */
    charsetReplaced: string | null;
  }[];
  /** IBExpert's formatter options, the ones this formatter has too */
  style: FormatStyle | null;
}

export interface StatementRange {
  from: number;
  to: number;
  /** Past the terminator */
  end: number;
  /** isql commands are Firebird's, psql ones PostgreSQL's: no server takes either */
  kind: { type: "sql" } | { type: "set_term"; terminator: string } | { type: "isql" } | { type: "psql" };
  unterminatedLiteral: boolean;
}

export interface ScriptOptions {
  /** Stop at the first statement that fails */
  stopOnError: boolean;
  /** Commit after each DDL statement, until the script says otherwise */
  autoDdl: boolean;
  /** All or nothing, in a transaction of the script's own */
  atomic: boolean;
}

/** A statement of a script that did not run to its end */
export interface ScriptProblem {
  index: number;
  from: number;
  to: number;
  /** `null` for an isql command, passed over */
  error: string | null;
  sqlcode: number | null;
}

export interface DiagramColumn {
  name: string;
  typeName: string;
  domain: string | null;
  primaryKey: boolean;
  foreignKey: boolean;
  required: boolean;
}

export interface DiagramTable {
  name: string;
  columns: DiagramColumn[];
  /** Related tables the diagram does not show */
  hidden: string[];
}

/** A foreign key: `from` holds it, `to` has the key it points at */
export interface DiagramReference {
  name: string;
  from: string;
  fromColumns: string[];
  to: string;
  toColumns: string[];
}

/** A statement an editor ran */
export interface HistoryEntry {
  id: number;
  /** Milliseconds since 1970, when it last ran */
  at: number;
  sql: string;
  elapsedMs: number;
  /** What the server said, when it failed */
  error: string | null;
  /** Times in a row it was run */
  runs: number;
}

/** How a script's file holds its text */
export interface FileFormat {
  encoding: "utf8" | "utf8_bom" | "utf16_le" | "utf16_be" | "win1252";
  /** Lines end in CR LF; the editor's text has LF alone */
  crlf: boolean;
}

export interface ScriptFile {
  text: string;
  format: FileFormat;
}

/** An editor's page as it is kept between runs of the app */
export interface SessionPage {
  /** The name it was given, if one was */
  title: string | null;
  file: string | null;
  format: FileFormat | null;
  /** Null when it is the file's, unchanged */
  text: string | null;
}

/** An editor as it is kept between runs of the app */
export interface SessionTab {
  registration: string;
  title: string;
  /** Never none */
  pages: SessionPage[];
  /** Which was in front */
  page: number;
  /** It was the one in front of its registration's editors */
  front: boolean;
}

/** Every database's SQL editors, each one's in the order they were shown */
export interface Session {
  tabs: SessionTab[];
}

/** A name, and how SQL writes it in its database */
export interface Word {
  name: string;
  sql: string;
}

export interface CatalogRelation extends Word {
  kind: "table" | "view" | "system";
  /** `type` as it would be declared: `VARCHAR(60)` */
  /** `key` is the key the column is part of, the primary one before a unique one,
   *  and `key_position` where it is in that key, from 0 */
  columns: (Word & { type: string; key: "primary" | "unique" | null; key_position: number | null })[];
  /** Its PostgreSQL schema: where `schema.` completes it */
  schema?: string;
  /** What the explorer names it, where that is not `name` */
  object?: string;
}

/** Every name an SQL editor completes */
export interface CompletionCatalog {
  relations: CatalogRelation[];
  /** `object`: what the explorer names it, where that is not `name` */
  others: (Word & { kind: ObjectKind; object?: string })[];
  /** Every foreign key: what a join is written from */
  references: DiagramReference[];
}

export interface Diagram {
  tables: DiagramTable[];
  references: DiagramReference[];
  /** Every table of the database */
  all: string[];
}

export type JoinKind = "inner" | "left" | "right" | "full";
export type Aggregate = "count" | "sum" | "avg" | "min" | "max";

export interface QueryTable {
  name: string;
  /** What the statement calls it: its name, unless it is there twice */
  alias: string;
}

export interface QueryJoin {
  kind: JoinKind;
  /** Aliases */
  left: string;
  right: string;
  /** A column of `left` and the column of `right` it equals */
  on: [string, string][];
}

export interface QueryColumn {
  table: string;
  column: string;
  alias: string | null;
  aggregate: Aggregate | null;
  sort: "asc" | "desc" | null;
  /** As it is written after the column: `> 10`, `IS NULL` */
  filter: string | null;
  output: boolean;
}

export interface QuerySpec {
  tables: QueryTable[];
  joins: QueryJoin[];
  columns: QueryColumn[];
  distinct: boolean;
  first: number | null;
}

export interface DebugVar {
  name: string;
  kind: "input" | "output" | "local";
  typeName: string;
  /** `null` is NULL */
  value: string | null;
}

export interface DebugNote {
  line: number;
  what: string;
}

/** A routine opened to debug */
export interface DebugTarget {
  source: string;
  inputs: DebugVar[];
  outputs: string[];
  /** The statements the debugger will refuse to run */
  notes: DebugNote[];
}

/** Where a debugged run is. `finished` waits for its transaction to be
 *  ended; `stopped` and `failed` have rolled it back. */
export interface DebugState {
  run: number;
  state: "paused" | "finished" | "ended" | "stopped" | "failed";
  line: number | null;
  endLine: number | null;
  variables: DebugVar[];
  /** The rows suspended since the last event */
  rows: (string | null)[][];
  rowCount: number;
  notes: DebugNote[];
  error: string | null;
}

export type DebugCommand = "step" | "continue" | "stop" | "commit" | "rollback" | "";

export type DiffKind = "only_source" | "only_target" | "different";

export interface DiffRow {
  kind: DiffKind;
  key: (string | null)[];
  changes: { column: string; source: string | null; target: string | null }[];
}

/** Two tables' rows compared: counts of them all, and as many differences
 *  as were kept */
export interface Comparison {
  key: string[];
  columns: string[];
  notes: string[];
  sourceRows: number;
  targetRows: number;
  same: number;
  onlySource: number;
  onlyTarget: number;
  different: number;
  rows: DiffRow[];
  truncated: boolean;
  deletes: string;
  updates: string;
  inserts: string;
  cancelled: boolean;
}

/** The `compare-progress` event */
export interface CompareProgress {
  run: number;
  phase: string;
  rows: number;
}

export type AdminView = "monitor" | "users";

/** What a monitoring session writes down; what is left out takes its default */
export interface TraceOptions {
  thresholdMs?: number;
  wholeServer?: boolean;
  explainedPlans?: boolean;
  prepares?: boolean;
  context?: boolean;
  include?: string;
  exclude?: string;
}

/** One second of a session, on the server's clock */
export interface TraceSecond {
  at: number;
  events: number;
  statements: number;
  errors: number;
  /** Connections made */
  connects: number;
  average: number;
  /** What 95 in 100 statements stayed under, in ms */
  high: number;
  fetches: number;
  reads: number;
  writes: number;
  marks: number;
  attachments: number;
}

/** The `trace-tick` event, and what a session answers about itself */
export interface TraceTick {
  run: number;
  standing: "recording" | "stopped" | "ended" | "failed" | "opened";
  error: string | null;
  total: number;
  /** The number of the oldest event still kept in memory */
  first: number;
  gaps: number;
  notices: string[];
  /** Who made the most connections, and how many */
  connector: [string, number] | null;
  seconds: TraceSecond[];
  log: string;
}

export interface TraceFilter {
  group: string;
  attachment: number | null;
  minMs: number;
  text: string;
}

export interface TraceRow {
  seq: number;
  at: string;
  kind: string;
  failed: boolean;
  attachment: number | null;
  depth: number;
  what: string;
  ms: number | null;
  fetches: number;
}

export interface TraceTable {
  name: string;
  natural: number;
  index: number;
  update: number;
  insert: number;
  delete: number;
  backout: number;
  purge: number;
  expunge: number;
}

export interface TraceEvent {
  at: string;
  kind: string;
  outcome: "ok" | "failed" | "unauthorized";
  database: string;
  attachment: number | null;
  user: string;
  role: string;
  charset: string;
  address: string;
  process: string;
  transaction: number | null;
  transactionOptions: string;
  statement: number | null;
  object: string;
  sql: string;
  plan: string;
  params: string[];
  records: number | null;
  ms: number | null;
  reads: number;
  writes: number;
  fetches: number;
  marks: number;
  tables: TraceTable[];
  message: string;
}

/** What the runs of one statement add up to */
export interface TraceStatement {
  sql: string;
  runs: number;
  ms: number;
  slowest: number;
  fetches: number;
  reads: number;
  records: number;
  natural: number;
  sorts: boolean;
  plan: string;
  slowestEvent: number;
  /** Bytes, 0 when it was never caught running */
  memory: number;
}

export interface TraceDetail {
  seq: number;
  depth: number;
  event: TraceEvent;
  statement: TraceStatement | null;
}

export interface MemoryUse {
  id: number;
  attachment: number;
  user: string | null;
  address: string | null;
  sql: string | null;
  used: number;
  peak: number;
}

/** A transaction open a long while, holding garbage back */
export interface OpenTransaction {
  id: number;
  attachment: number;
  user: string | null;
  address: string | null;
  process: string | null;
  seconds: number;
  snapshot: boolean;
  read_only: boolean;
}

export interface TraceMemory {
  used: number;
  peak: number;
  attachments: MemoryUse[];
  statements: MemoryUse[];
  /** Open a minute or more, the oldest first */
  transactions: OpenTransaction[];
}

/** A session of the Firebird 5 profiler, written down in the database */
export interface ProfileSession {
  id: number;
  attachment: number;
  user: string | null;
  description: string | null;
  started: string | null;
  finished: string | null;
}

/** Times are nanoseconds */
export interface ProfiledStatement {
  id: number;
  parent: number | null;
  kind: string | null;
  package: string | null;
  routine: string | null;
  sql: string | null;
  runs: number;
  total: number;
}

export interface ProfiledLine {
  statement: number;
  line: number;
  column: number;
  count: number;
  min: number;
  max: number;
  total: number;
}

export interface ProfiledSource {
  statement: number;
  cursor: number;
  cursor_name: string | null;
  cursor_line: number | null;
  id: number;
  parent: number | null;
  level: number;
  access_path: string | null;
  opens: number;
  fetches: number;
  total: number;
}

export interface Profile {
  session: ProfileSession;
  statements: ProfiledStatement[];
  lines: ProfiledLine[];
  sources: ProfiledSource[];
}

export interface TraceRecorded {
  path: string;
  name: string;
  bytes: number;
}

/** The `service-output` event */
export interface ServiceOutput {
  run: number;
  lines: string[];
}

export interface ServiceResult {
  end: "finished" | "cancelled";
  lines: string[];
}

/** The `script-progress` event */
// ── The Script Executive ────────────────────────────────────────────────

export type Operation =
  | "create" | "alter" | "createOrAlter" | "recreate" | "drop" | "comment" | "grant" | "revoke"
  | "insert" | "update" | "updateOrInsert" | "delete" | "merge" | "select" | "execute"
  | "commit" | "rollback" | "setGenerator" | "connect" | "other";

export type SubjectKind =
  | "table" | "view" | "procedure" | "function" | "package" | "trigger" | "domain" | "generator"
  | "exception" | "index" | "role" | "user" | "udf" | "database" | "block";

/** What a statement is about, read from its first words */
export interface Subject {
  operation: Operation;
  kind: SubjectKind | null;
  /** As the catalog stores it */
  name: string | null;
  /** The column of a COMMENT ON COLUMN, the table of an index or trigger */
  member: string | null;
}

/** One statement of a script, as the Script Executive lists it */
export interface ScriptBlock {
  /** Among the script's statements, from 0 */
  index: number;
  /** In the text, in UTF-16 code units */
  from: number;
  to: number;
  /** Where it starts, from 1, and how many lines it spans */
  line: number;
  lines: number;
  kind: "sql" | "isql";
  subject: Subject;
  /** Its first characters, on one line */
  summary: string;
}

/** A select's first rows, or what SHOW answers, as text */
export interface StepRows {
  columns: string[];
  rows: string[][];
  /** It returned more than these */
  more: boolean;
}

export type RunOutcome =
  | { status: "done"; statementType: string; records: Records; rows?: StepRows }
  /** An isql command followed: SET AUTODDL, SET NAMES, CONNECT, CREATE DATABASE, SHELL */
  | { status: "applied"; note?: string }
  | { status: "skipped"; note: string | null }
  | { status: "failed"; sqlcode: number; message: string };

/** A statement once run. One of a file an INPUT reads carries the INPUT's
 *  index, and `within` says which file and line: of those only failures and
 *  what was not run for a reason are told, the INPUT itself following. */
export type ExecutiveStep = { index: number; ms: number; within?: { file: string; line: number } } & RunOutcome;

export interface ExecutiveProgress {
  run: number;
  steps: ExecutiveStep[];
  /** Statements gone through, of `total` chosen */
  at: number;
  total: number;
}

export interface ExecutiveOptions {
  stopOnError: boolean;
  autoDdl: boolean;
  rollbackOnStop: boolean;
  /** A transaction still active at the end */
  atEnd: "ask" | "commit" | "rollback";
  /** Run what SHELL asks of the system's shell; saved panels before it have none */
  allowShell?: boolean;
}

export interface ExecutiveEnd {
  statements: number;
  done: number;
  failed: number;
  skipped: number;
  ddl: number;
  cancelled: boolean;
  stopped: boolean;
  /** A transaction is left for the panel to end */
  active: boolean;
  /** Statements run from the files INPUTs read, beside `statements` */
  included: number;
  elapsedMs: number;
  /** Since the last progress event */
  steps: ExecutiveStep[];
  ended: "commit" | "rollback" | null;
  endError: string | null;
}

/** A script on disk, outlined to be run without being loaded */
export interface FileOutline {
  /** Its first statements: past a limit they are counted, not listed */
  blocks: ScriptBlock[];
  total: number;
  size: number;
  /** The character set it was read as */
  readAs: string;
}

/** What a run runs */
/** What a run runs; a text's path is the folder its relative INPUTs are in */
export type ExecutiveSource = { type: "text"; text: string; path: string | null } | { type: "file"; path: string };

/** The run asks for a CONNECT's password */
export interface ExecutivePasswordAsk {
  run: number;
  database: string;
  user: string;
}

/** A run asks the values of a statement's parameters */
/** A script statement that creates or changes an object, beside the
 *  object's DDL in the database: `current` is null when it has none */
export interface Compared {
  index: number;
  kind: string;
  name: string;
  script: string;
  current: string | null;
  same: boolean;
}

/** The statements of the file an INPUT names */
export interface InputOutline {
  file: string;
  blocks: ScriptBlock[];
  total: number;
}

export interface ExecutiveParamsAsk {
  run: number;
  sql: string;
  names: (string | null)[];
  types: ColumnInfo[];
}

export interface ScriptProgress {
  run: number;
  at: number;
  statements: number;
  failed: number;
  problems: ScriptProblem[];
}

export interface ScriptEnd {
  statements: number;
  done: number;
  failed: number;
  skipped: number;
  /** DDL statements among those done */
  ddl: number;
  cancelled: boolean;
  /** The transaction left active */
  tx: number | null;
  /** An atomic script's end */
  ended: TxEnd | null;
  elapsedMs: number;
  /** Those no progress event carried */
  problems: ScriptProblem[];
}

/** A statement with its `:name`s turned into `?`, and each `?`'s name */
export interface Parameters {
  sql: string;
  /** `null` for a `?` */
  names: (string | null)[];
}

// The object viewers

export type TabShape = "grid" | "sql" | "text" | "data";

/** One tab of a viewer, before its content is asked for */
export interface TabInfo {
  id: string;
  label: string;
  shape: TabShape;
}

export type CellKind = "text" | "number" | "flag" | "code";

export interface GridColumn {
  label: string;
  kind: CellKind;
}

export interface ObjectRef {
  kind: ObjectKind;
  name: string;
}

/** Something to do to an object, or to a part of it */
export interface Action {
  id: string;
  label: string;
  /** It asks for values first */
  form: boolean;
  /** It destroys something */
  danger: boolean;
}

export type FieldKind = "text" | "password" | "code" | "number" | "check" | "select" | "combo";

export interface FormField {
  id: string;
  label: string;
  kind: FieldKind;
  /** What is there now; a check's is "true" or "false" */
  value: string;
  options: string[];
  required: boolean;
  hint: string | null;
}

/** What an action asks before it can be a script */
export interface Form {
  title: string;
  fields: FormField[];
}

export interface ActionScript {
  script: string;
  /** What the script is about: the object, and the part of it */
  title: string;
  /** The name the object goes by once the script ran, when it renames it */
  renamed: string | null;
}

export interface GridRow {
  cells: Cell[];
  /** The object the row stands for, which opening the row opens */
  open: ObjectRef | null;
  /** What the section's row actions act on */
  key: string | null;
}

export interface GridSection {
  /** `null` for a tab's only grid */
  title: string | null;
  columns: GridColumn[];
  rows: GridRow[];
  /** What can be done here */
  actions: Action[];
  /** What can be done to a row that has a key */
  row_actions: Action[];
}

export type TabContent =
  | { shape: "grid"; sections: GridSection[] }
  /** `editable`: the text can be changed and compiled back */
  | { shape: "sql"; text: string; editable: boolean }
  | { shape: "text"; text: string; editable: boolean }
  /** A query for the viewer to run and page through; `edit` when its rows
   *  can be changed */
  | { shape: "data"; sql: string; edit: RowEditing | null };

/** How a table's rows can be changed from the grid */
export interface RowEditing {
  /** The columns that tell a row from every other */
  key: string[];
  /** The columns a value can be typed into */
  editable: string[];
}

export interface Assign {
  column: string;
  /** `null` is NULL */
  value: Cell;
}

/** A result's column an INSERT writes, and the table's column it is */
export interface InsertColumn {
  index: number;
  name: string;
}

/** A script of a table's rows as INSERT statements */
export interface TableInserts {
  /** The script, unless it went to a file */
  script: string | null;
  rows: number;
  /** It stopped at what an editor holds */
  truncated: boolean;
}

/** What was done to a grid's rows and is not in the table yet */
export interface RowChanges {
  updates: { key: Cell[]; set: Assign[] }[];
  deletes: Cell[][];
  inserts: Assign[][];
}

/** A release newer than this build */
export interface UpdateAvailable {
  version: string;
  current: string;
  /** The release's page */
  page: string;
  /** Whether this install can replace itself */
  installable: boolean;
}

export const api = {
  charsets: () => invoke<string[]>("charsets"),
  /** The texts of a Mac's menu bar, by what each is for */
  menuTexts: (texts: Record<string, string>) => invoke<void>("menu_texts", { texts }),
  listRegistrations: () => invoke<RegistrationView[]>("list_registrations"),
  /** `passwordOf`: a registration whose password to keep, when none is given */
  saveRegistration: (registration: Registration, password: string | null, passwordOf: string | null = null) =>
    invoke<Registration>("save_registration", { registration, password, passwordOf }),
  /** Puts a registration in a folder: before or after `anchor`, or last in it */
  placeRegistration: (id: string, folder: string[], anchor: string | null, after: boolean) =>
    invoke<void>("place_registration", { id, folder, anchor, after }),
  /** Renames or moves an explorer folder: how many registrations went along */
  moveFolder: (from: string[], to: string[]) => invoke<number>("move_folder", { from, to }),
  deleteRegistration: (id: string) => invoke<void>("delete_registration", { id }),
  testConnection: (registration: Registration, password: string | null, passwordOf: string | null = null) =>
    invoke<ServerInfo>("test_connection", { registration, password, passwordOf }),
  connect: (id: string, password: string | null, remember: boolean) =>
    invoke<ServerInfo>("connect", { id, password, remember }),
  disconnect: (id: string) => invoke<void>("disconnect", { id }),
  explorerTree: (id: string) => invoke<TreeKind[]>("explorer_tree", { id }),
  /** `schema`: on PostgreSQL, the schema whose objects to list */
  objectList: (id: string, kind: ObjectKind, schema?: string) => invoke<DbObject[]>("object_list", { id, kind, schema: schema ?? null }),
  scriptRead: (path: string) => invoke<ScriptFile>("script_read", { path }),
  /** Answers the format written: UTF-8 where the one asked for lacks a character */
  scriptWrite: (path: string, text: string, format: FileFormat) => invoke<FileFormat>("script_write", { path, text, format }),
  /** False when the statement is not one that is kept */
  historyAdd: (id: string, sql: string, elapsedMs: number, error: string | null) =>
    invoke<boolean>("history_add", { id, sql, elapsedMs, error }),
  /** The latest first; those with `search` in them when it says anything */
  historyList: (id: string, search: string, limit: number) => invoke<HistoryEntry[]>("history_list", { id, search, limit }),
  historyClear: (id: string) => invoke<null>("history_clear", { id }),
  sessionLoad: () => invoke<Session>("session_load"),
  sessionSave: (session: Session) => invoke<null>("session_save", { session }),
  completionCatalog: (id: string) => invoke<CompletionCatalog>("completion_catalog", { id }),
  /** `dialect`: the engine of the registration the object is in */
  objectTabs: (kind: ObjectKind, dialect: Registration["engine"]) => invoke<TabInfo[]>("object_tabs", { kind, dialect }),
  objectTab: (id: string, kind: ObjectKind, name: string, tab: string) =>
    invoke<TabContent>("object_tab", { id, kind, name, tab }),
  /** The script that makes an editable tab's new text the object's */
  objectTabScript: (id: string, kind: ObjectKind, name: string, tab: string, text: string) =>
    invoke<string>("object_tab_script", { id, kind, name, tab, text }),
  /** The form an action fills before it runs, with what is there now */
  objectActionForm: (id: string, kind: ObjectKind, name: string, action: string, key: string | null) =>
    invoke<Form>("object_action_form", { id, kind, name, action, key }),
  /** The script that carries an action out, with its form's values */
  objectActionScript: (
    id: string,
    kind: ObjectKind,
    name: string,
    action: string,
    key: string | null,
    values: Record<string, string>,
  ) => invoke<ActionScript>("object_action_script", { id, kind, name, action, key, values }),
  /** The script that makes a grid's changes the table's */
  /** How a table's rows can be changed; `null` when they cannot */
  rowEditing: (id: string, table: string) => invoke<RowEditing | null>("row_editing", { id, table }),
  dataChangesScript: (id: string, table: string, changes: RowChanges) =>
    invoke<string>("data_changes_script", { id, table, changes }),
  resultInserts: (result: number, table: string, columns: InsertColumn[], row: number | null, path: string | null) =>
    invoke<TableInserts>("result_inserts", { result, table, columns, row, path }),
  tableInserts: (id: string, table: string, row: Assign[] | null, path: string | null) =>
    invoke<TableInserts>("table_inserts", { id, table, row, path }),
  objectDropScript: (id: string, kind: ObjectKind, name: string) => invoke<string>("object_drop_script", { id, kind, name }),
  objectTemplate: (id: string, kind: ObjectKind) => invoke<string>("object_template", { id, kind }),
  extractMetadata: (id: string, objects: ObjectRef[]) => invoke<string>("extract_metadata", { id, objects }),

  editorBegin: (id: string, options: TxOptions) => invoke<number>("editor_begin", { id, options }),
  editorEnd: (id: string, tx: number, how: TxEnd) => invoke<void>("editor_end", { id, tx, how }),
  editorCancel: (id: string) => invoke<boolean>("editor_cancel", { id }),
  editorDescribe: (id: string, tx: number, sql: string) => invoke<ColumnInfo[]>("editor_describe", { id, tx, sql }),
  editorExecute: (
    id: string,
    tx: number,
    sql: string,
    params: (string | null)[],
    options: { plan: boolean; performance: boolean },
    first: number,
  ) => invoke<Executed>("editor_execute", { id, tx, sql, params, options, first }),
  resultFetch: (result: number, max: number) => invoke<ResultView>("result_fetch", { result, max }),
  resultRows: (result: number, from: number, count: number) => invoke<Cell[][]>("result_rows", { result, from, count }),
  resultBlob: (result: number, row: number, col: number, max: number) =>
    invoke<BlobView | null>("result_blob", { result, row, col, max }),
  /** Writes the cell's whole blob to a file; the bytes written come back */
  resultBlobSave: (result: number, row: number, col: number, path: string) =>
    invoke<number>("result_blob_save", { result, row, col, path }),
  /** `text` laid out by `style`; the text itself when it cannot be followed */
  formatSql: (text: string, style: FormatStyle) => invoke<string>("format_sql", { text, style }),
  ibexpertScan: (source: Registration, password: string) => invoke<IbexpertFound>("ibexpert_scan", { source, password }),
  formatStyleLoad: () => invoke<FormatStyle>("format_style_load"),
  /** The style a new installation formats by */
  formatStyleDefault: () => invoke<FormatStyle>("format_style_default"),
  formatStyleSave: (style: FormatStyle) => invoke<void>("format_style_save", { style }),
  formatStyleExport: (path: string, style: FormatStyle) => invoke<void>("format_style_export", { path, style }),
  formatStyleImport: (path: string) => invoke<FormatStyle>("format_style_import", { path }),
  resultClose: (result: number) => invoke<void>("result_close", { result }),
  resultSort: (result: number, sort: Sort | null) => invoke<ResultView>("result_sort", { result, sort }),
  resultSummary: (result: number, columns: number[]) =>
    invoke<[ResultView, ColumnSummary[]]>("result_summary", { result, columns }),
  resultExport: (result: number, path: string, options: ExportOptions) =>
    invoke<ExportSummary>("result_export", { result, path, options }),
  scriptRun: (id: string, run: number, tx: number | null, txOptions: TxOptions, text: string, options: ScriptOptions) =>
    invoke<ScriptEnd>("script_run", { id, run, tx, txOptions, text, options }),
  scriptCancel: (id: string, run: number) => invoke<boolean>("script_cancel", { id, run }),
  executiveOutline: (text: string) => invoke<ScriptBlock[]>("executive_outline", { text }),
  executiveRun: (
    run: number,
    registration: string | null,
    charset: string | null,
    source: ExecutiveSource,
    only: number[] | null,
    /** What is left out of the files its INPUTs read, by the INPUT's index */
    within: Record<number, number[]> | null,
    options: ExecutiveOptions,
  ) => invoke<ExecutiveEnd>("executive_run", { run, registration, charset, source, only, within, options }),
  executiveCompare: (registration: string, text: string) => invoke<Compared[]>("executive_compare", { registration, text }),
  executiveInputOutline: (name: string, script: string | null, charset: string | null) =>
    invoke<InputOutline>("executive_input_outline", { name, script, charset }),
  executiveConnectLines: (registration: string, withPassword: boolean) =>
    invoke<string>("executive_connect_lines", { registration, withPassword }),
  executiveOutlineFile: (path: string, charset: string | null) =>
    invoke<FileOutline>("executive_outline_file", { path, charset }),
  executiveCancel: (run: number) => invoke<boolean>("executive_cancel", { run }),
  executivePassword: (run: number, password: string | null) => invoke<void>("executive_password", { run, password }),
  executiveParams: (run: number, values: (string | null)[] | null) => invoke<void>("executive_params", { run, values }),
  executiveEnd: (run: number, how: "commit" | "rollback") => invoke<void>("executive_end", { run, how }),
  /** The grids of the activity monitor ("monitor", `idle` for the idle
   *  statements too) or of the server's users ("users") */
  adminView: (id: string, view: AdminView, idle: boolean) => invoke<GridSection[]>("admin_view", { id, view, idle }),
  /** What a tool asks before it runs; `key` is the row it acts on */
  adminForm: (id: string, tool: string, key: string | null) => invoke<Form>("admin_form", { id, tool, key }),
  /** The script that carries a tool out, to be shown and then run */
  adminScript: (id: string, tool: string, key: string | null, values: Record<string, string>) =>
    invoke<ActionScript>("admin_script", { id, tool, key, values }),
  /** Runs a service on the registration's server; its output comes as
   *  `service-output` events, and what no event carried with the answer */
  serviceRun: (id: string, run: number, tool: string, values: Record<string, string>) =>
    invoke<ServiceResult>("service_run", { id, run, tool, values }),
  serviceCancel: (run: number) => invoke<boolean>("service_cancel", { run }),
  /** Starts monitoring a connected registration's server; `trace-tick`
   *  events named by `run` follow */
  traceStart: (id: string, run: number, options: TraceOptions) => invoke<TraceTick>("trace_start", { id, run, options }),
  traceStop: (run: number) => invoke<boolean>("trace_stop", { run }),
  traceClose: (run: number) => invoke<void>("trace_close", { run }),
  traceState: (run: number) => invoke<TraceTick>("trace_state", { run }),
  tracePage: (run: number, filter: TraceFilter, offset: number, limit: number) =>
    invoke<{ matching: number; rows: TraceRow[] }>("trace_page", { run, filter, offset, limit }),
  traceEvent: (run: number, seq: number) => invoke<TraceDetail>("trace_event", { run, seq }),
  traceTop: (run: number, by: string, sortingOnly: boolean, limit: number) =>
    invoke<TraceStatement[]>("trace_top", { run, by, sortingOnly, limit }),
  traceMemory: (run: number) => invoke<TraceMemory | null>("trace_memory", { run }),
  profilerStart: (id: string) => invoke<number>("profiler_start", { id }),
  profilerFinish: (id: string, discard: boolean) => invoke<void>("profiler_finish", { id, discard }),
  profilerSessions: (id: string) => invoke<ProfileSession[]>("profiler_sessions", { id }),
  profilerReport: (id: string, profile: number) => invoke<Profile>("profiler_report", { id, profile }),
  profilerDelete: (id: string, profile: number) => invoke<void>("profiler_delete", { id, profile }),
  traceSessions: (id: string) => invoke<TraceRecorded[]>("trace_sessions", { id }),
  /** Opens a recorded session's log as the session `run` */
  /** Asks the latest release whether it is newer than this build */
  updateCheck: () => invoke<UpdateAvailable | null>("update_check"),
  /** Fetches the update found and restarts into it; answers only on failure */
  updateInstall: () => invoke<void>("update_install"),
  /** Shows the folder of a registration's logs in the file manager */
  traceFolder: (id: string) => invoke<void>("trace_folder", { id }),
  traceOpen: (run: number, path: string) => invoke<TraceTick>("trace_open", { run, path }),
  /** The tables named and what is within `depth` references of them; the
   *  whole database's when none is named */
  diagram: (id: string, tables: string[], depth: number) => invoke<Diagram>("diagram", { id, tables, depth }),
  writeTextFile: (path: string, text: string) => invoke<null>("write_text_file", { path, text }),
  /** Compares a table of the source registration with one of the target's */
  dataCompare: (run: number, source: string, sourceTable: string, target: string, targetTable: string) =>
    invoke<Comparison>("data_compare", { run, source, sourceTable, target, targetTable }),
  dataCompareCancel: (run: number) => invoke<boolean>("data_compare_cancel", { run }),
  /** The tables and views named, the references between them, and the
   *  names of all the others */
  querySources: (id: string, names: string[]) => invoke<Diagram>("query_sources", { id, names }),
  /** The SELECT the parts make */
  queryBuild: (id: string, spec: QuerySpec) => invoke<string>("query_build", { id, spec }),
  debugOpen: (id: string, kind: ObjectKind, name: string) => invoke<DebugTarget>("debug_open", { id, kind, name }),
  /** Starts a run; what it does arrives as `debug-state` events */
  debugStart: (id: string, run: number, kind: ObjectKind, name: string, inputs: (string | null)[], breakpoints: number[], step: boolean) =>
    invoke<null>("debug_start", { id, run, kind, name, inputs, breakpoints, step }),
  debugCommand: (run: number, command: DebugCommand, breakpoints: number[] | null) =>
    invoke<boolean>("debug_command", { run, command, breakpoints }),
  /** `dialect` is the engine whose SQL the text is */
  sqlStatements: (text: string, dialect: Registration["engine"]) => invoke<StatementRange[]>("sql_statements", { text, dialect }),
  statementParameters: (sql: string, dialect: Registration["engine"]) => invoke<Parameters>("statement_parameters", { sql, dialect }),
  /** Starts the agent, Claude Code or Codex, in `folder`, or with no project in the app's own
   *  folder, ending one that runs: which start it
   *  is, what its `agent-output` and `agent-exit` events carry */
  agentStart: (kind: AgentKind, folder: string | null, cols: number, rows: number) =>
    invoke<number>("agent_start", { kind, folder, cols, rows }),
  agentInput: (run: number, data: string) => invoke<null>("agent_input", { run, data }),
  agentResize: (run: number, cols: number, rows: number) => invoke<null>("agent_resize", { run, cols, rows }),
  agentStop: () => invoke<null>("agent_stop"),
  /** The window's answer to an `agent-request` */
  agentReply: (request: number, reply: unknown) => invoke<null>("agent_reply", { request, reply }),
  /** Gives the agent rows the user chose: the id it reads them by */
  agentShare: (run: number, label: string, database: string, columns: SharedColumn[], rows: Cell[][]) =>
    invoke<string>("agent_share", { run, label, database, columns, rows }),
};

/** Which agent the panel runs: the user's own `claude` or `codex` */
export type AgentKind = "claude" | "codex";

export interface SharedColumn {
  name: string;
  type: string;
}

/** What the agent asks the window for */
export type AgentRequest =
  | { kind: "run"; request: number; registration: string; sql: string }
  | { kind: "open"; request: number; registration: string; sql: string; title: string | null; executive: boolean }
  | { kind: "connect"; request: number; registration: string }
  | { kind: "disconnect"; request: number; registration: string };

/** The most rows, and characters, a share takes (the backend's limits) */
export const SHARE_ROWS = 1000;
export const SHARE_CHARS = 400_000;

export function serverSummary(s: ServerInfo): string {
  if (s.engine === "postgres") return `PostgreSQL ${s.engine_version} · ${s.encoding}`;
  return `Firebird ${s.engine_version} · ODS ${s.ods_major}.${s.ods_minor} · dialect ${s.dialect} · ${s.charset}`;
}
