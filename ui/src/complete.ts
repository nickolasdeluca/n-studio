// Completion of a database's own names in SQL: relations and what else a
// statement names, a relation's columns after its name or its alias and a
// dot, the columns of what the statement already reads from, and after
// JOIN the joins its foreign keys offer, written whole with an alias.
// Keywords are the language's own source (firebird.ts).
import {
  autocompletion,
  closeCompletion,
  completionStatus,
  currentCompletions,
  insertCompletionText,
  moveCompletionSelection,
  pickedCompletion,
  selectedCompletionIndex,
  startCompletion,
  type Completion,
  type CompletionContext,
  type CompletionResult,
} from "@codemirror/autocomplete";
import { syntaxTree, type Language } from "@codemirror/language";
import { EditorState, Prec, StateEffect, StateField, type Extension, type Transaction, type TransactionSpec } from "@codemirror/state";
import { Decoration, EditorView, keymap, ViewPlugin, type Command, type DecorationSet, type ViewUpdate } from "@codemirror/view";
import { api, type CatalogRelation, type CompletionCatalog, type DiagramReference, type ObjectKind, type Word } from "./api";
import { t } from "./i18n";
import { blanked, joinsFor, qualifier, sources, statementAt, stored, type Fold, type Source } from "./sqlScope";
import { engineOf, useStore } from "./store";

interface Names {
  relations: Map<string, CatalogRelation>;
  /** Everything that completes where no relation is named before a dot */
  top: Completion[];
  /** A relation's columns as they complete: as they are matched against
   *  what is typed, and as they are listed before anything is */
  columns: Map<CatalogRelation, { typed: Completion[]; listed: Completion[] }>;
  references: DiagramReference[];
  /** What is not a relation, by name, and what its viewer names it */
  others: Map<string, { kind: ObjectKind; object: string }>;
  /** How the database folds names that are not quoted */
  fold: Fold;
  /** PostgreSQL's schemas that hold a relation: what `schema.` completes */
  schemas: Set<string>;
}

/** By registration. Read when an editor first asks, and again after the
 *  explorer's tree is: that is what a refresh and a changed catalog do. */
const loaded = new Map<string, Promise<Names | null>>();
/** The last of them read, for what must be known at once: kept through a
 *  refresh until the new one arrives */
const ready = new Map<string, Names>();

useStore.subscribe((state, before) => {
  for (const id of loaded.keys()) {
    const tree = state.trees[id];
    if (!tree || (tree.loading && !before.trees[id]?.loading)) loaded.delete(id);
  }
});

/** What a completion is, said in the list's first column. The language's
 *  own source calls a keyword "keyword", a type "type" and a built-in
 *  function "variable". */
const KINDS: Record<string, string> = {
  table: t("Table"),
  view: t("View"),
  system: t("System"),
  column: t("Column"),
  alias: t("Alias"),
  join: t("Join"),
  procedure: t("Procedure"),
  function: t("Function"),
  package: t("Package"),
  generator: t("Generator"),
  exception: t("Exception"),
  domain: t("Domain"),
  materialized_view: t("Materialized View"),
  sequence: t("Sequence"),
  schema: t("Schema"),
  extension: t("Extension"),
  keyword: t("Keyword"),
  type: t("Type"),
  variable: t("Built-in"),
};

const relationBoost = {
  table: 0,
  view: 0,
  // Rarely what is meant, and there are many of them
  system: -20,
};

/**
 * Writes a completion over the whole name the cursor is in, and not only
 * the part before it: picked in the middle of a name, it replaces the name.
 */
const whole = (text: string): Completion["apply"] => (view, completion, from, to) => {
  const rest = /^[\w$]*/.exec(view.state.sliceDoc(to, Math.min(view.state.doc.length, to + 256)))?.[0].length ?? 0;
  view.dispatch({ ...insertCompletionText(view.state, text, from, to + rest), annotations: pickedCompletion.of(completion) });
};

/** A completion that knows the text it writes, for when several are
 *  written at once */
interface Named extends Completion {
  sql?: string;
}

const word = (w: Word, rest: Partial<Completion>): Named => ({ label: w.name, apply: whole(w.sql), sql: w.sql, ...rest });

/** What a list of columns starts with before anything is typed: the
 *  primary key, then the unique ones. Small, so that it only breaks ties. */
const KEY_BOOST = { primary: 2, unique: 1 };
/** A key's columns in the order the key declares them: each one a little
 *  less than the one before, never as little as the next kind of key */
const keyBoost = (key: keyof typeof KEY_BOOST, position: number | null) =>
  KEY_BOOST[key] - Math.min(position ?? 0, 99) / 100;
const KEY_NAMES = { primary: "PK", unique: "UK" };

function names(catalog: CompletionCatalog, fold: Fold): Names {
  const relations = new Map(catalog.relations.map((r) => [r.name, r]));
  // What the search_path finds is also its schema's: `public.produto`
  for (const r of catalog.relations) if (r.schema !== undefined && !r.name.includes(".")) relations.set(`${r.schema}.${r.name}`, r);
  const top = [
    ...catalog.relations.map((r) => word(r, { type: r.kind, boost: relationBoost[r.kind] })),
    ...catalog.others.filter((o) => !OPENED_ONLY.has(o.kind)).map((o) => word(o, { type: o.kind satisfies ObjectKind, boost: -1 })),
  ];
  // Of two kinds with one name, the first the catalog gives
  const others = new Map(catalog.others.toReversed().map((o) => [o.name, { kind: o.kind, object: o.object ?? o.name }]));
  const schemas = new Set(catalog.relations.flatMap((r) => (r.schema === undefined ? [] : [r.schema])));
  return { relations, top, columns: new Map(), references: catalog.references, others, fold, schemas };
}

function namesOf(registration: string): Promise<Names | null> {
  let pending = loaded.get(registration);
  if (!pending) {
    // A catalog that cannot be read completes nothing; the editor still works
    const fold = foldOf(registration);
    pending = api.completionCatalog(registration).then((catalog) => names(catalog, fold), () => null);
    loaded.set(registration, pending);
    void pending.then((n) => {
      if (loaded.get(registration) !== pending) return;
      if (n) ready.set(registration, n);
      else loaded.delete(registration);
    });
  }
  return pending;
}

/** How a registration's database folds names */
function foldOf(registration: string): Fold {
  return engineOf(registration) === "postgres" ? "lower" : "upper";
}

/** Reads a registration's names before the first key asks for them */
export function prepareCompletion(registration: string): void {
  if (useStore.getState().servers[registration]) void namesOf(registration);
}

/**
 * A relation's columns. `keysFirst` is how they are listed before anything
 * is typed: the keys ahead. Typed against, the nearest match leads and a
 * key is a column like the others.
 */
function columnsOf(all: Names, relation: CatalogRelation, keysFirst: boolean, boost = 0): Completion[] {
  let columns = all.columns.get(relation);
  if (!columns) {
    const typed = relation.columns.map((c) =>
      word(c, { type: "column", detail: `${c.key ? `${KEY_NAMES[c.key]} · ` : ""}${c.type} · ${relation.name}` }),
    );
    const listed = typed.map((option, i) => {
      const { key, key_position } = relation.columns[i];
      return key ? { ...option, boost: keyBoost(key, key_position) } : option;
    });
    columns = { typed, listed };
    all.columns.set(relation, columns);
  }
  const options = keysFirst ? columns.listed : columns.typed;
  return boost ? options.map((c) => ({ ...c, boost: boost + (c.boost ?? 0) })) : options;
}

/** What is named in DDL alone: opened from the text, never completed */
const OPENED_ONLY = new Set<ObjectKind>(["trigger", "index", "udf"]);

/** What comes before the name of what a statement reads */
const SOURCE_LEAD = /\b(?:from|join|update|into|using)\s+$/i;

/** An object's name in the text, which opens it */
export interface Link {
  from: number;
  to: number;
  kind: ObjectKind;
  name: string;
}

/** What a name stands for, in a statement that reads from `inStatement`;
 *  `asSource` when it is where the statement says what it reads */
function objectNamed(all: Names, name: string, inStatement: Source[], asSource: boolean): { kind: ObjectKind; name: string } | null {
  // The catalog's own tables are not in the explorer either
  const open = (r: CatalogRelation | undefined) => (r && r.kind !== "system" ? { kind: r.kind, name: r.object ?? r.name } : null);
  // An alias hides a relation of the same name
  const aliased = inStatement.find((s) => s.alias === name);
  if (aliased) return open(all.relations.get(aliased.relation));
  // A column of what the statement reads is that column, though a table
  // has its name, except where the statement names what it reads
  if (!asSource && inStatement.some((s) => all.relations.get(s.relation)?.columns.some((c) => c.name === name))) return null;
  const relation = all.relations.get(name);
  if (relation) return open(relation);
  const other = all.others.get(name);
  return other ? { kind: other.kind, name: other.object } : null;
}

/**
 * The names between `from` and `to` that stand for an object, for opening
 * it: a relation, an alias of one in its statement, or what else the
 * database has by that name. Not a column, a word in a string or a comment,
 * nor a name the database does not have.
 */
function linksIn(state: EditorState, all: Names, from: number, to: number): Link[] {
  const doc = state.doc;
  const start = Math.max(0, from - REACH);
  const text = doc.sliceString(start, Math.min(doc.length, to + REACH));
  const clean = blanked(text);
  // What each statement reads from, read once for all its names
  const read = new Map<number, Source[]>();
  const sourcesAt = (pos: number) => {
    const statement = statementAt(clean, pos - start).from;
    let found = read.get(statement);
    if (!found) read.set(statement, (found = sources(text, pos - start, all.fold)));
    return found;
  };
  const links: Link[] = [];
  syntaxTree(state).iterate({
    from,
    to,
    enter(node) {
      if (node.name !== "Identifier" && node.name !== "QuotedIdentifier") return;
      const line = doc.lineAt(node.from);
      // After a dot it is a column, or a package's member; on PostgreSQL,
      // after a schema's, what the schema holds
      const before = qualifier(line.text.slice(0, node.from - line.from), all.fold);
      if (before !== null && !all.schemas.has(before)) return;
      const asSource = SOURCE_LEAD.test(clean.slice(Math.max(0, node.from - start - 40), node.from - start));
      const name = stored(doc.sliceString(node.from, node.to), all.fold);
      const object = objectNamed(all, before === null ? name : `${before}.${name}`, sourcesAt(node.from), asSource);
      if (object) links.push({ from: node.from, to: node.to, ...object });
    },
  });
  return links;
}

/** The object the name at `pos` stands for, as `linksIn` reads it */
export async function objectAt(state: EditorState, pos: number, registration: string): Promise<{ kind: ObjectKind; name: string } | null> {
  const all = await namesOf(registration);
  if (!all) return null;
  const line = state.doc.lineAt(pos);
  const link = linksIn(state, all, line.from, line.to).find((l) => l.from <= pos && pos <= l.to);
  return link ? { kind: link.kind, name: link.name } : null;
}

/** The catalog has been read: the links in view are looked for again */
const catalogRead = StateEffect.define<null>();

/**
 * The names in view that a double click opens, drawn as links. Looked for
 * in what is in view only, again as it is scrolled or changed, and once the
 * catalog arrives: until then, and on a database without one, there are none.
 */
export function objectLinks(registration: () => string | undefined | null): Extension {
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet = Decoration.none;
      names: Names | null = null;
      /** The reading of the catalog this view waits for */
      awaited: Promise<Names | null> | null = null;
      /** A registration whose catalog could not be read: not asked again
       *  at every key, only when something else reads it */
      failed: string | null = null;
      gone = false;
      stop: () => void;
      constructor(view: EditorView) {
        this.find(view);
        // Connected, disconnected or refreshed with the text as it was:
        // nothing in the view changes, so it is told
        const watched = (s: ReturnType<typeof useStore.getState>) => {
          const id = registration();
          return id ? `${!!s.servers[id]}:${!!s.trees[id]?.loading}` : "";
        };
        let was = watched(useStore.getState());
        this.stop = useStore.subscribe((state) => {
          const now = watched(state);
          if (now === was) return;
          was = now;
          if (!this.gone) queueMicrotask(() => !this.gone && view.dispatch({ effects: catalogRead.of(null) }));
        });
      }
      destroy() {
        this.gone = true;
        this.stop();
      }
      update(update: ViewUpdate) {
        const arrived = update.transactions.some((tr) => tr.effects.some((e) => e.is(catalogRead)));
        if (arrived || update.docChanged || update.viewportChanged || syntaxTree(update.state) !== syntaxTree(update.startState)) {
          this.find(update.view);
        }
      }
      find(view: EditorView) {
        const id = registration();
        if (!id || !useStore.getState().servers[id]) {
          this.decorations = Decoration.none;
          // Connected again, it is read again: what failed may work now
          this.failed = null;
          return;
        }
        const all = ready.get(id) ?? null;
        this.names = all;
        // Read for the first time, or again after a refresh: drawn when it comes
        let pending = loaded.get(id);
        if (!pending && this.failed !== id) pending = namesOf(id);
        if (pending && pending !== this.awaited) {
          this.awaited = pending;
          void pending.then((n) => {
            this.failed = n ? null : id;
            if (n && n !== this.names && !this.gone) view.dispatch({ effects: catalogRead.of(null) });
          });
        }
        if (!all) {
          this.decorations = Decoration.none;
          return;
        }
        const marks = view.visibleRanges.flatMap(({ from, to }) =>
          linksIn(view.state, all, from, to).map((l) =>
            Decoration.mark({
              class: "cm-objectLink",
              attributes: { title: t("Double-click to open {name}", { name: l.name }) },
            }).range(l.from, l.to),
          ),
        );
        this.decorations = Decoration.set(marks, true);
      }
    },
    { decorations: (plugin) => plugin.decorations },
  );
}

/** How far around the cursor a statement is looked for */
const REACH = 20_000;
// A list made before anything was typed is made again at the first letter,
// and one made for some letters when the last of them is deleted: the two
// are not in the same order (`columnsOf`)
const NOTHING = /^$/;
const WORD = /^[\w$]+$/;
const QUOTED = /^"[^"]*"?$/;

/** What was begun with a quote is matched and written with its quotes */
function inQuotes(option: Completion): Completion {
  const name = `"${option.label.replaceAll('"', '""')}"`;
  return { ...option, label: name, apply: whole(name), sql: name } as Named;
}

async function complete(context: CompletionContext, registration: string | undefined): Promise<CompletionResult | null> {
  if (!registration || !useStore.getState().servers[registration]) return null;
  const inside = syntaxTree(context.state).resolveInner(context.pos, -1).name;
  if (inside === "String" || inside === "LineComment" || inside === "BlockComment") return null;

  const typed = context.matchBefore(/[\w$]*/);
  let from = typed ? typed.from : context.pos;
  let to: number | undefined;
  // A quoted name being typed is replaced whole, quotes and all
  const doc = context.state.doc;
  const quoted = from > 0 && doc.sliceString(from - 1, from) === '"';
  if (quoted) {
    from -= 1;
    if (doc.sliceString(context.pos, context.pos + 1) === '"') to = context.pos + 1;
  }

  const line = doc.lineAt(from);
  const fold = foldOf(registration);
  const parent = qualifier(doc.sliceString(line.from, from), fold);
  if (!parent && from === context.pos && !context.explicit) return null;

  const all = await namesOf(registration);
  if (!all || context.aborted) return null;

  const start = Math.max(0, context.pos - REACH);
  const inReach = sources(doc.sliceString(start, Math.min(doc.length, context.pos + REACH)), context.pos - start, fold);
  const bare = from === context.pos;
  const result = (options: Completion[]): CompletionResult =>
    quoted ? { from, to, options: options.map(inQuotes), validFor: QUOTED } : { from, options, validFor: bare ? NOTHING : WORD };

  if (parent) {
    // An alias hides a relation of the same name
    const aliased = inReach.find((s) => s.alias === parent);
    const relation = all.relations.get(aliased ? aliased.relation : parent);
    if (relation) return result(columnsOf(all, relation, bare));
    // After a PostgreSQL schema, what it holds, named without it
    return all.schemas.has(parent) ? result(inSchema(all, parent)) : null;
  }

  const here: Completion[] = [];
  const seen = new Set<CatalogRelation>();
  for (const source of inReach) {
    const relation = all.relations.get(source.relation);
    if (!relation) continue;
    if (source.alias) here.push({ label: source.alias, apply: whole(source.written), type: "alias", detail: relation.name, boost: 10 });
    if (!seen.has(relation)) {
      seen.add(relation);
      here.push(...columnsOf(all, relation, bare, 5));
    }
  }
  // After JOIN, what the foreign keys of the statement's tables lead to
  // comes first, written with its alias and its condition
  if (!quoted && /\bjoin\s+$/i.test(doc.sliceString(Math.max(start, from - 200), from))) {
    const others = sources(doc.sliceString(start, from) + doc.sliceString(context.pos, Math.min(doc.length, context.pos + REACH)), from - start, fold);
    here.unshift(...joins(all, others));
  }
  return result(here.length ? [...here, ...all.top] : all.top);
}

/** A PostgreSQL schema's relations and other objects, as they complete
 *  after `schema.`: by their own names */
function inSchema(all: Names, schema: string): Completion[] {
  const prefix = `${schema}.`;
  const options: Completion[] = [];
  const seen = new Set<string>();
  for (const [name, r] of all.relations) {
    if (r.schema !== schema || seen.has(r.object ?? r.name)) continue;
    seen.add(r.object ?? r.name);
    const own = name.startsWith(prefix) ? name.slice(prefix.length) : name;
    const sql = (r.object ?? r.sql).slice((r.object ?? r.sql).lastIndexOf(".") + 1);
    options.push(word({ name: own, sql }, { type: r.kind, boost: relationBoost[r.kind] }));
  }
  for (const [name, o] of all.others) {
    if (!name.startsWith(prefix) || OPENED_ONLY.has(o.kind)) continue;
    const own = name.slice(prefix.length);
    options.push(word({ name: own, sql: /^[a-z_][a-z0-9_$]*$/.test(own) ? own : `"${own.replaceAll('"', '""')}"` }, { type: o.kind, boost: -1 }));
  }
  return options;
}

/** The joins the foreign keys offer, each as the text that writes it */
function joins(all: Names, inStatement: ReturnType<typeof sources>): Completion[] {
  const options: Completion[] = [];
  const seen = new Set<string>();
  for (const join of joinsFor(inStatement, all.references)) {
    const relation = all.relations.get(join.relation);
    const other = all.relations.get(join.with.relation);
    if (!relation || !other) continue;
    const sql = (r: CatalogRelation, column: string) => r.columns.find((c) => c.name === column)?.sql ?? column;
    // Its keywords in the capitals the statement is written in
    const upper = /[A-Z]/.test(join.alias);
    const on = join.on
      .map(([own, theirs]) => `${join.alias}.${sql(relation, own)} = ${join.with.written}.${sql(other, theirs)}`)
      .join(upper ? " AND " : " and ");
    const text = `${relation.sql} ${join.alias} ${upper ? "ON" : "on"} ${on}`;
    if (seen.has(text)) continue;
    seen.add(text);
    // Matched by the relation's name alone, and ahead of the bare name
    options.push({ label: relation.name, displayLabel: text, apply: whole(text), type: "join", boost: 99 });
  }
  return options;
}

/** The cursor went along a name, without typing, while a list was open */
function alongName(tr: Transaction): boolean {
  if (tr.docChanged || !tr.selection || !tr.isUserEvent("select") || completionStatus(tr.startState) !== "active") return false;
  const from = tr.startState.selection.main;
  const to = tr.newSelection.main;
  if (!from.empty || !to.empty || from.head === to.head) return false;
  // Still in the name: past a dot or a space, the list was for something else
  return /^[\w$]+$/.test(tr.newDoc.sliceString(Math.min(from.head, to.head), Math.max(from.head, to.head)));
}

/** The effect `startCompletion` dispatches, which the library keeps to
 *  itself: taken from a dispatch it is given, once */
let startEffect: StateEffect<unknown> | null | undefined;

function startEffectOf(state: EditorState): StateEffect<unknown> | null {
  if (startEffect === undefined) {
    startEffect = null;
    const dispatch = (spec: TransactionSpec) => {
      const effects = spec.effects;
      startEffect = (Array.isArray(effects) ? effects[0] : effects) ?? null;
    };
    startCompletion({ state, dispatch } as unknown as EditorView);
  }
  return startEffect;
}

/**
 * An open list follows the cursor along a name: each letter the cursor
 * passes going right narrows the list to what starts the name up to there,
 * and going left widens it again, as IBExpert's does. On its own a list
 * closes when the cursor moves without typing.
 *
 * The list is asked for again in the transaction that moves the cursor, so
 * it stays on the screen while the new one is made. Asked for afterwards,
 * it would close and open at every key, which is seen as a flicker; that
 * is still what happens should the library stop handing its effect over.
 */
const followCursor: Extension = [
  EditorState.transactionExtender.of((tr) => {
    if (!alongName(tr)) return null;
    const effect = startEffectOf(tr.startState);
    return effect ? { effects: effect } : null;
  }),
  EditorView.updateListener.of((update) => {
    if (!update.selectionSet || completionStatus(update.state) !== null) return;
    if (update.transactions.some(alongName)) startCompletion(update.view);
  }),
];

/**
 * Several names picked from an open list, as IBExpert's takes them: Shift
 * with the down arrow marks the name the list is on and goes to the next,
 * Shift with the up arrow goes back and takes the mark away, and Enter
 * writes all of them, separated by commas, each after the qualifier the
 * list was opened for (`c.ID, c.NOME`).
 *
 * What is marked is from where the marking began to where the list is
 * now, both included: the place it began is all that is kept.
 */
const setAnchor = StateEffect.define<number | null>();
const anchor = StateField.define<number | null>({
  create: () => null,
  update(value, tr) {
    for (const effect of tr.effects) if (effect.is(setAnchor)) return effect.value;
    // Typing makes another list, and a closed one has nothing marked
    return tr.docChanged || completionStatus(tr.state) !== "active" ? null : value;
  },
});

/** The places marked in the list, first and last, if any are */
function marked(state: EditorState): [number, number] | null {
  const from = state.field(anchor, false) ?? null;
  const at = selectedCompletionIndex(state);
  return from === null || at === null ? null : [Math.min(from, at), Math.max(from, at)];
}

const mark = (forward: boolean): Command => (view) => {
  const { state } = view;
  const at = selectedCompletionIndex(state);
  if (completionStatus(state) !== "active" || at === null) return false;
  // The list goes round at its ends: marking stops there
  if (forward ? at >= currentCompletions(state).length - 1 : at <= 0) return true;
  if (state.field(anchor) === null) view.dispatch({ effects: setAnchor.of(at) });
  moveCompletionSelection(forward)(view);
  return true;
};

/** A plain arrow goes back to one name */
const unmark: Command = (view) => {
  if (view.state.field(anchor, false) != null) view.dispatch({ effects: setAnchor.of(null) });
  return false;
};

const acceptMarked: Command = (view) => {
  const { state } = view;
  const range = marked(state);
  if (!range || range[0] === range[1]) return false;
  const options = currentCompletions(state).slice(range[0], range[1] + 1) as Named[];
  // Over the whole name the cursor is in, as one completion is written
  const head = state.selection.main.head;
  const line = state.doc.lineAt(head);
  const before = line.text.slice(0, head - line.from);
  const typed = /"[^"]*$|[\w$]*$/.exec(before)?.[0] ?? "";
  const rest = /^[\w$]*"?/.exec(line.text.slice(head - line.from))?.[0] ?? "";
  // The qualifier the list was opened after goes before every name
  const prefix = /((?:"(?:[^"]|"")+"|[A-Za-z_][\w$]*)\s*\.\s*)$/.exec(before.slice(0, before.length - typed.length))?.[1] ?? "";
  const text = options.map((o, i) => (i ? prefix : "") + (o.sql ?? o.label)).join(", ");
  view.dispatch({
    ...insertCompletionText(state, text, head - typed.length, head + rest.length),
    annotations: pickedCompletion.of(options[0]),
  });
  closeCompletion(view);
  return true;
};

/** Shows what is marked: the list is the library's, and says which of its
 *  lines is which by their ids */
const showMarked = ViewPlugin.fromClass(
  class {
    update(update: ViewUpdate) {
      const range = marked(update.state);
      const was = marked(update.startState);
      if (!range && !was) return;
      update.view.requestMeasure({
        key: this,
        read: () => update.view.dom.ownerDocument.querySelectorAll<HTMLElement>(".cm-tooltip-autocomplete > ul > li"),
        write: (lines) => {
          for (const line of lines) {
            const index = Number(line.id.slice(line.id.lastIndexOf("-") + 1));
            line.classList.toggle("cm-completionMarked", !!range && index >= range[0] && index <= range[1]);
          }
        },
      });
    }
  },
);

const multiple: Extension = [
  anchor,
  showMarked,
  Prec.highest(
    keymap.of([
      { key: "Shift-ArrowDown", run: mark(true) },
      { key: "Shift-ArrowUp", run: mark(false) },
      { key: "ArrowDown", run: unmark },
      { key: "ArrowUp", run: unmark },
      { key: "PageDown", run: unmark },
      { key: "PageUp", run: unmark },
      { key: "Enter", run: acceptMarked },
    ]),
  ),
];

/** The list as this editor shows it: what each name is in a first column,
 *  then the name, then what is known of it */
export const completionList: Extension = [followCursor, multiple, autocompletion({
  icons: false,
  addToOptions: [
    {
      position: 20,
      render(completion) {
        const kind = document.createElement("span");
        kind.className = `cm-completionKind cm-completionKind-${completion.type ?? "none"}`;
        kind.textContent = KINDS[completion.type ?? ""] ?? "";
        return kind;
      },
    },
  ],
})];

/** Completes the names of the database `registration` says the editor is
 *  on, in `language`: the SQL of that database's engine */
export function catalogCompletion(registration: () => string | undefined, language: Language): Extension {
  return language.data.of({
    autocomplete: (context: CompletionContext) => complete(context, registration()),
  });
}
