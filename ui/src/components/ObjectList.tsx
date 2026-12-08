import { useVirtualizer } from "@tanstack/react-virtual";
import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { objectActions } from "../actions";
import type { DbObject, TreeKind } from "../api";
import { openObject } from "../dock";
import { t } from "../i18n";
import { Icon, kindColor } from "../icons";
import { keys, useObjects, useStore } from "../store";
import { useContextMenu } from "./ContextMenu";

const ROW = 22;

/** The objects of the kind selected in the explorer, beneath it */
export function ObjectList() {
  const selection = useStore((s) => s.selection);
  const registration = useStore((s) => s.registrations.find((r) => r.id === selection?.id));
  const server = useStore((s) => (selection ? s.servers[selection.id] : undefined));
  const tree = useStore((s) => (selection ? s.trees[selection.id] : undefined));
  const list = useObjects(selection?.id, selection?.kind, selection?.schema);

  if (!selection || !registration) return <Empty text={t("Select a database in the explorer.")} />;
  if (!server) return <Empty text={t("{name} is not connected.", { name: registration.name })} />;

  if (!selection.kind) {
    // A PostgreSQL database shows its schemas' kinds when a schema is
    // selected, and what it holds beside them otherwise
    const kinds = (tree?.data ?? []).filter((k) => k.schema === selection.schema);
    return <KindSummary id={selection.id} schema={selection.schema} kinds={kinds} loading={!tree?.data && !tree?.error} />;
  }
  const kind = tree?.data?.find((k) => k.kind === selection.kind && k.schema === selection.schema);
  if (list?.error) return <Empty text={list.error} error />;
  const label = kind ? t(kind.label) : selection.kind;
  return (
    <Objects
      key={`${selection.id}:${selection.kind}:${selection.schema ?? ""}`}
      id={selection.id}
      kind={selection.kind}
      schema={selection.schema}
      label={selection.schema === undefined ? label : `${selection.schema} · ${label}`}
      objects={list?.data}
      selected={selection.object}
    />
  );
}

function Objects(props: {
  id: string;
  kind: string;
  schema?: string;
  label: string;
  objects?: DbObject[];
  selected?: string;
}) {
  const { id, kind, schema, label, objects, selected } = props;
  const [filter, setFilter] = useState("");
  const deferred = useDeferredValue(filter.trim().toUpperCase());
  const scroller = useRef<HTMLDivElement>(null);

  const rows = useMemo(
    () =>
      (objects ?? []).filter(
        (o) =>
          !deferred ||
          // Quoted names can be mixed-case
          (o.label ?? o.name).toUpperCase().includes(deferred) ||
          o.parent?.toUpperCase().includes(deferred) ||
          o.description?.toUpperCase().includes(deferred),
      ),
    [objects, deferred],
  );
  const hasParent = rows.some((o) => o.parent);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW,
    overscan: 20,
  });

  // Several can be picked, for what applies to a selection; the explorer
  // follows the one picked last
  const [picked, setPicked] = useState<ReadonlySet<string>>(() => new Set(selected ? [selected] : []));
  const anchor = useRef<string | null>(selected ?? null);
  const showMenu = useContextMenu((m) => m.show);
  useEffect(() => {
    // Selected elsewhere (the explorer): that one alone
    setPicked((now) => (selected && now.has(selected) ? now : new Set(selected ? [selected] : [])));
  }, [selected]);

  const reveal = (name: string) => {
    const s = useStore.getState();
    s.select({ id, kind, object: name, schema });
    // Reveal it in the tree, too
    s.toggle(keys.registration(id), true);
    if (schema !== undefined) s.toggle(keys.schema(id, schema), true);
    s.toggle(keys.kind(id, kind, schema), true);
  };

  const choose = (o: DbObject, e: React.MouseEvent) => {
    const from = rows.findIndex((r) => r.name === anchor.current);
    const to = rows.indexOf(o);
    if (e.shiftKey && from >= 0) {
      setPicked(new Set(rows.slice(Math.min(from, to), Math.max(from, to) + 1).map((r) => r.name)));
    } else if (e.metaKey || e.ctrlKey) {
      const next = new Set(picked);
      if (!next.delete(o.name)) next.add(o.name);
      setPicked(next);
      anchor.current = o.name;
    } else {
      setPicked(new Set([o.name]));
      anchor.current = o.name;
    }
    reveal(o.name);
  };

  const menu = (o: DbObject, e: React.MouseEvent) => {
    e.preventDefault();
    let names = picked;
    if (!picked.has(o.name)) {
      names = new Set([o.name]);
      setPicked(names);
      anchor.current = o.name;
      reveal(o.name);
    }
    // In the list's order, which is the order a script lists them in
    const objects = rows.filter((r) => names.has(r.name)).map((r) => ({ kind, name: r.name }));
    showMenu(e.clientX, e.clientY, objectActions(id, objects));
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      setPicked(new Set(rows.map((r) => r.name)));
    } else if (e.key === "Enter" && selected) {
      e.preventDefault();
      openObject(id, kind, selected);
    }
  };

  const grid = hasParent ? "grid-cols-[minmax(10rem,2fr)_minmax(8rem,1.4fr)_3fr]" : "grid-cols-[minmax(10rem,2fr)_3fr]";

  return (
    <div className="flex h-full flex-col bg-panel">
      <div className="flex h-8 shrink-0 items-center gap-2 border-b border-line px-2">
        <Icon name={kind} className={`shrink-0 ${kindColor[kind] ?? ""}`} />
        <span className="font-medium whitespace-nowrap">{label}</span>
        <span className="whitespace-nowrap text-faint tabular-nums">
          {objects
            ? deferred
              ? `${rows.length.toLocaleString()} / ${objects.length.toLocaleString()}`
              : objects.length.toLocaleString()
            : t("Loading…")}
        </span>
        {picked.size > 1 && <span className="whitespace-nowrap text-muted">{t("{n} selected", { n: picked.size.toLocaleString() })}</span>}
        <label className="ml-auto flex h-6 w-48 min-w-16 shrink items-center gap-1.5 rounded border border-line bg-bg px-1.5 focus-within:border-accent">
          <Icon name="search" size={12} className="text-faint" />
          <input
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setFilter("")}
            placeholder={t("Filter")}
            aria-label={t("Filter objects")}
            spellCheck={false}
            className="w-full bg-transparent outline-none placeholder:text-faint"
          />
        </label>
      </div>
      <div className={`grid ${grid} h-6 shrink-0 items-center gap-3 border-b border-line bg-panel-2 px-2 text-muted`}>
        <span>{t("Name")}</span>
        {hasParent && <span>{t("Table")}</span>}
        <span>{t("Description")}</span>
      </div>
      <div
        ref={scroller}
        tabIndex={0}
        onKeyDown={onKeyDown}
        aria-multiselectable
        role="listbox"
        aria-label={label}
        className="scroll-thin min-h-0 flex-1 overflow-auto outline-none"
      >
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {virtualizer.getVirtualItems().map((v) => {
            const o = rows[v.index];
            return (
              <div
                key={o.name}
                role="option"
                aria-selected={picked.has(o.name)}
                className={`absolute left-0 grid w-full ${grid} items-center gap-3 px-2 whitespace-nowrap ${
                  picked.has(o.name) ? "bg-selected" : "hover:bg-hover"
                }`}
                style={{ top: v.start, height: ROW }}
                onMouseDown={(e) => e.button === 0 && choose(o, e)}
                onDoubleClick={() => openObject(id, kind, o.name)}
                onContextMenu={(e) => menu(o, e)}
                title={o.description ?? undefined}
              >
                <span className="truncate">{o.label ?? o.name}</span>
                {hasParent && <span className="truncate text-muted">{o.parent}</span>}
                <span className="truncate text-muted">{o.description?.split("\n")[0]}</span>
              </div>
            );
          })}
        </div>
        {objects && rows.length === 0 && (
          <p className="p-3 text-muted">{deferred ? t("Nothing matches the filter.") : t("None.")}</p>
        )}
      </div>
    </div>
  );
}

function KindSummary({ id, schema, kinds, loading }: { id: string; schema?: string; kinds: TreeKind[]; loading: boolean }) {
  if (loading) return <Empty text={t("Loading…")} />;
  return (
    <div className="scroll-thin h-full overflow-auto bg-panel">
      <div className="grid h-6 grid-cols-[1fr_6rem] items-center border-b border-line bg-panel-2 px-2 text-muted">
        <span>{t("Object type")}</span>
        <span className="text-right">{t("Count")}</span>
      </div>
      {kinds.map((k) => (
        <div
          key={k.kind}
          className="grid h-[22px] grid-cols-[1fr_6rem] items-center px-2 hover:bg-hover"
          onDoubleClick={() => useStore.getState().select({ id, kind: k.kind, schema })}
        >
          <span className="flex items-center gap-1.5">
            <Icon name={k.kind} className={kindColor[k.kind]} />
            {t(k.label)}
          </span>
          <span className={`text-right tabular-nums ${k.count ? "" : "text-faint"}`}>{k.count.toLocaleString()}</span>
        </div>
      ))}
    </div>
  );
}

function Empty({ text, error }: { text: string; error?: boolean }) {
  return (
    <div className={`grid h-full place-items-center bg-panel p-4 text-center ${error ? "text-danger" : "text-muted"}`}>
      {text}
    </div>
  );
}
