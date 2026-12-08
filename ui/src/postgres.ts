// PostgreSQL's SQL for CodeMirror: CodeMirror's own dialect, which knows
// dollar quoting, E'' strings and `::`, with keywords completing where a
// keyword can be, as Firebird's do.
import type { CompletionContext } from "@codemirror/autocomplete";
import { LanguageSupport } from "@codemirror/language";
import { keywordCompletionSource, PostgreSQL } from "@codemirror/lang-sql";

const keywordSource = keywordCompletionSource(PostgreSQL, true);

/** Not after a dot, where only a column follows, nor inside a quoted name */
function keywordCompletion(context: CompletionContext) {
  const word = context.matchBefore(/[\w$]*/);
  const before = context.state.sliceDoc(Math.max(0, (word ? word.from : context.pos) - 1), word ? word.from : context.pos);
  return before === "." || before === '"' ? null : keywordSource(context);
}

export const postgresSql = new LanguageSupport(PostgreSQL.language, [PostgreSQL.language.data.of({ autocomplete: keywordCompletion })]);
