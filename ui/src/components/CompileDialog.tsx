// A change to the catalog, before it is made: the script that makes it, for
// the user to read, and then run whole or not at all.
import { useState } from "react";
import { api, errorText, type ScriptProblem } from "../api";
import { metadataChanged } from "../changes";
import { closePanel, openEditor } from "../dock";
import { t } from "../i18n";
import { request, type PendingAction } from "../pending";
import { defaultTx, newRun, runScript } from "../script";
import { engineOf, useStore, type Dialog } from "../store";
import { useViewers } from "../viewers";
import { Button, Modal } from "./Modal";

type Compile = Extract<Dialog, { type: "compile" }>;

const plain = { plan: false, performance: false };

/** PostgreSQL's way, which has no Script Executive yet: the script's
 *  statements one by one in `tx`, up to the first that fails */
async function runStatements(registration: string, tx: number, script: string) {
  const ranges = (await api.sqlStatements(script, "postgres")).filter((r) => r.kind.type === "sql");
  let done = 0;
  for (const [index, r] of ranges.entries()) {
    try {
      await api.editorExecute(registration, tx, script.slice(r.from, r.to), [], plain, 0);
      done++;
    } catch (e) {
      const problem: ScriptProblem = { index, from: r.from, to: r.to, error: errorText(e), sqlcode: null };
      return { problems: [problem], done };
    }
  }
  return { problems: [] as ScriptProblem[], done };
}

interface Failure {
  /** What the server refused, with the statement it refused */
  problems: ScriptProblem[];
  /** What went wrong outside any statement */
  note?: string;
}

export function CompileDialog({ dialog }: { dialog: Compile }) {
  const { registration, script } = dialog;
  const [running, setRunning] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const close = () => useStore.getState().openDialog(null);
  // Back to the form it came from, with what was typed in it
  const cancel = () => useStore.getState().openDialog(dialog.back ?? null);

  const compile = async () => {
    if (running) return;
    setRunning(true);
    setFailure(null);
    const problems: ScriptProblem[] = [];
    if (dialog.tx !== undefined) {
      await within(dialog.tx);
      setRunning(false);
      return;
    }
    if (engineOf(registration) === "postgres") {
      await ownTransaction();
      setRunning(false);
      return;
    }
    try {
      const options = { stopOnError: true, autoDdl: false, atomic: true };
      const end = await runScript(newRun(), registration, null, defaultTx, script, options, (e) => problems.push(...e.problems));
      const errors = [...problems, ...end.problems].filter((p) => p.error !== null);
      if (errors.length === 0 && end.ended === "commit") {
        metadataChanged(registration);
        dialog.done?.();
        close();
        return;
      }
      setFailure({
        problems: errors,
        note: errors.length > 0 ? t("Nothing was changed: the transaction was rolled back.") : t("There is nothing to run in this script."),
      });
    } catch (e) {
      setFailure({ problems: [], note: errorText(e) });
    } finally {
      setRunning(false);
    }
  };

  // PostgreSQL: a transaction of the dialog's own, committed when every
  // statement ran and rolled back otherwise
  const ownTransaction = async () => {
    let tx: number | null = null;
    try {
      tx = await api.editorBegin(registration, defaultTx);
      const { problems, done } = await runStatements(registration, tx, script);
      if (problems.length === 0 && done > 0) {
        await api.editorEnd(registration, tx, "commit");
        metadataChanged(registration);
        dialog.done?.();
        close();
        return;
      }
      await api.editorEnd(registration, tx, "rollback");
      setFailure({
        problems,
        note: problems.length > 0 ? t("Nothing was changed: the transaction was rolled back.") : t("There is nothing to run in this script."),
      });
    } catch (e) {
      if (tx !== null) await api.editorEnd(registration, tx, "rollback").catch(() => {});
      setFailure({ problems: [], note: errorText(e) });
    }
  };

  // In an editor's transaction, which stays as it was: a savepoint is what
  // undoes the statements that ran when one of them fails
  const within = async (tx: number) => {
    const postgres = engineOf(registration) === "postgres";
    const point = (sql: string) => api.editorExecute(registration, tx, sql, [], plain, 0);
    const problems: ScriptProblem[] = [];
    try {
      await point("SAVEPOINT NSTUDIO_ROWS");
      let errors: ScriptProblem[];
      let done: number;
      if (postgres) {
        ({ problems: errors, done } = await runStatements(registration, tx, script));
      } else {
        const options = { stopOnError: true, autoDdl: false, atomic: false };
        const end = await runScript(newRun(), registration, tx, defaultTx, script, options, (e) => problems.push(...e.problems));
        errors = [...problems, ...end.problems].filter((p) => p.error !== null);
        done = end.done;
      }
      if (errors.length === 0 && done > 0) {
        // PostgreSQL's RELEASE has no ONLY: it releases what came after too
        await point(postgres ? "RELEASE SAVEPOINT NSTUDIO_ROWS" : "RELEASE SAVEPOINT NSTUDIO_ROWS ONLY");
        dialog.done?.();
        close();
        return;
      }
      await point("ROLLBACK TO SAVEPOINT NSTUDIO_ROWS");
      setFailure({
        problems: errors,
        note: errors.length > 0 ? t("Nothing was changed: what had run was undone, and the transaction is as it was.") : t("There is nothing to run in this script."),
      });
    } catch (e) {
      setFailure({ problems: [], note: errorText(e) });
    }
  };

  const toEditor = () => {
    openEditor(registration, script);
    close();
  };

  return (
    <Modal
      title={dialog.title}
      width="w-[46rem]"
      onCancel={cancel}
      onSubmit={() => void compile()}
      footer={
        <>
          <Button onClick={toEditor}>{t("Open in SQL Editor")}</Button>
          <span className="flex-1" />
          {running && <span className="text-muted" role="status">{t("Running…")}</span>}
          <Button onClick={cancel} autoFocus={dialog.danger}>
            {dialog.back ? t("Back") : t("Cancel")}
          </Button>
          <Button primary={!dialog.danger} danger={dialog.danger} submit disabled={running} autoFocus={!dialog.danger}>
            {dialog.verb ?? (dialog.danger ? t("Run and Commit") : failure ? t("Compile Again") : t("Compile and Commit"))}
          </Button>
        </>
      }
    >
      <p className="mb-2 text-muted">
        {dialog.tx !== undefined
          ? t("These statements run in the editor's transaction, all of them or none. They are kept when it is committed, and undone if it is rolled back.")
          : t("These statements run in one transaction: committed if all of them succeed, rolled back otherwise.")}
      </p>
      <pre className="scroll-thin max-h-[22rem] overflow-auto rounded border border-line bg-bg p-2 font-mono text-[12px] select-text">
        {script}
      </pre>
      {failure && (
        <div className="mt-3 flex flex-col gap-2" role="alert">
          {failure.problems.map((p) => (
            <div key={p.index} className="rounded border border-danger/40 bg-danger/5 p-2">
              <div className="whitespace-pre-wrap text-danger select-text">{p.error}</div>
              <div className="mt-1 truncate font-mono text-[12px] text-muted" title={script.slice(p.from, p.to)}>
                {t("Statement {n}: {sql}", { n: p.index + 1, sql: script.slice(p.from, p.to).replace(/\s+/g, " ") })}
              </div>
            </div>
          ))}
          {failure.note && <p className={failure.problems.length > 0 ? "text-muted" : "text-danger"}>{failure.note}</p>}
        </div>
      )}
    </Modal>
  );
}

/** Viewers closing over what was typed and not compiled or applied */
export function DiscardDialog({ viewers, action }: { viewers: string[]; action?: PendingAction }) {
  // The map itself: a list made in the selector would be a new one each time
  const open = useViewers((s) => s.viewers);
  const names = viewers.map((id) => open[id]?.name ?? "");
  const close = () => useStore.getState().openDialog(null);
  const discard = () => {
    close();
    if (!action) {
      viewers.forEach(closePanel);
      return;
    }
    // Forgotten first, so that what goes on does not ask again
    viewers.forEach((id) => useViewers.getState().discard(id));
    request(action);
  };
  const one = names.length === 1 ? names[0] : null;
  const what = action ? { close: t("Close"), closePage: t("Close"), disconnect: t("Disconnect"), quit: t("Quit N Studio"), update: t("Update and Restart") }[action.kind] : t("Close");
  return (
    <Modal
      title={one ? `${what}: ${one}` : what}
      width="w-[26rem]"
      onCancel={close}
      onSubmit={discard}
      footer={
        <>
          <span className="flex-1" />
          <Button onClick={close} autoFocus>
            {t("Keep Editing")}
          </Button>
          <Button danger submit>
            {t("Discard Changes")}
          </Button>
        </>
      }
    >
      {one ? (
        <p>{t("{name} has changes that were not compiled or applied. Going on discards them.", { name: one })}</p>
      ) : (
        <>
          <p>{t("These objects have changes that were not compiled or applied. Going on discards them.")}</p>
          <ul className="mt-1.5 list-disc pl-5 text-muted">
            {names.map((name, i) => (
              <li key={i}>{name}</li>
            ))}
          </ul>
        </>
      )}
    </Modal>
  );
}
