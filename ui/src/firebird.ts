// Firebird SQL for CodeMirror: the keywords of Firebird 5 (reserved and not),
// its types and built-in functions, PSQL included, and the editor's look in
// the app's tokens.
import type { CompletionContext } from "@codemirror/autocomplete";
import { HighlightStyle, LanguageSupport, syntaxHighlighting } from "@codemirror/language";
import { SQLDialect, keywordCompletionSource } from "@codemirror/lang-sql";
import { EditorView } from "@codemirror/view";
import { tags } from "@lezer/highlight";

const keywords = `
absolute action active add admin after all alter always and any as asc ascending at auto autonomous
before begin between bit_length block break by
call caller cascade case cast character_length char_length check close coalesce collate collation column
comment commit committed computed conditional connect constraint containing continue create cross current
current_connection current_date current_role current_time current_timestamp current_transaction
current_user cursor
data database day deallocate debug declare default deferred delete deleting deterministic desc descending
descriptor disconnect distinct do domain drop
else end entry_point escape exception execute exists exit external extract
fetch file filter first first_value for foreign free_it from full function
gdscode generated generator global grant granted grantor group
having hour
identity if ignore immediate in inactive increment index inner input_type insert inserting into is
isolation
join
key
lag last last_value lateral lead leading leave left length level like limbo linger local localtime
localtimestamp lock lower
manual matched matching max merge message middlename min minute module_name month
names national natural no not nulls null nullif
octet_length of offset on only open option or order os_name outer output_type over overflow overlay
package page page_size pages parameter partition password percent_rank plan position post_event precision
primary privileges procedure protected
range rank read recreate recursive references release replace requests reserv reserving restart restrict
retain returning returns revoke right role rollback row_count row_number rows
savepoint scalar_array schema second segment select sensitive sequence set shadow shared similar
singular size skip snapshot some sort sql sqlcode sqlstate stability start starting statement
statistics sub_type substring suspend
table temporary then ties time timeout to trailing transaction trigger trim truncate type
uncommitted union unique update updating upper user using
value values variable varying view
wait weekday when where while window with without work write
year yearday
`;

const types = `
bigint binary blob boolean char character date decfloat decimal double float int int128 integer nchar
numeric real smallint time timestamp varbinary varchar zone
`;

const builtins = `
abs acos acosh ascii_char ascii_val asin asinh atan atan2 atanh avg base64_decode base64_encode bin_and
bin_not bin_or bin_shl bin_shr bin_xor bit_length blob_append ceil ceiling char_to_uuid compare_decfloat
corr cos cosh cot count covar_pop covar_samp crypt_hash cume_dist dateadd datediff decode decrypt
encrypt exp first_day floor gen_id gen_uuid hash hex_decode hex_encode last_day list ln log log10 lpad
make_dbkey maxvalue minvalue mod normalize_decfloat nth_value ntile overlay pi position power quantize
rand rdb$get_context rdb$get_transaction_cn rdb$role_in_use rdb$set_context regr_avgx regr_avgy
regr_count regr_intercept regr_r2 regr_slope regr_sxx regr_sxy regr_syy replace reverse right round
rpad rsa_decrypt rsa_encrypt rsa_private rsa_public rsa_sign_hash rsa_verify_hash sign sin sinh sqrt
stddev_pop stddev_samp sum tan tanh totalorder trunc unicode_char unicode_val uuid_to_char var_pop
var_samp
`;

const words = (s: string) => s.trim().split(/\s+/).join(" ");

export const firebirdDialect = SQLDialect.define({
  keywords: words(keywords),
  types: words(types),
  builtin: words(builtins),
  // Double quotes name identifiers (dialect 3)
  identifierQuotes: '"',
  operatorChars: "*+-%<>!=&|^~/:",
  // :name in PSQL and parameters
  specialVar: ":",
  hashComments: false,
  slashComments: false,
  spaceAfterDashes: false,
  doubleDollarQuotedStrings: false,
  // _UTF8 'text' introducers
  charSetCasts: true,
  // q'{…}' strings (Firebird 3+)
  plsqlQuotingMechanism: true,
});

const keywordSource = keywordCompletionSource(firebirdDialect, true);

/** Keywords complete where a keyword can be: not after a dot, where only a
 *  column follows, and not inside a quoted name */
function keywordCompletion(context: CompletionContext) {
  const word = context.matchBefore(/[\w$]*/);
  const before = context.state.sliceDoc(Math.max(0, (word ? word.from : context.pos) - 1), word ? word.from : context.pos);
  return before === "." || before === '"' ? null : keywordSource(context);
}

export const firebirdSql = new LanguageSupport(firebirdDialect.language, [
  firebirdDialect.language.data.of({ autocomplete: keywordCompletion }),
]);

const highlight = HighlightStyle.define([
  { tag: tags.keyword, color: "var(--sql-keyword)", fontWeight: "600" },
  { tag: [tags.typeName, tags.standard(tags.name)], color: "var(--sql-type)" },
  { tag: [tags.string, tags.special(tags.string)], color: "var(--sql-string)" },
  { tag: [tags.number, tags.bool, tags.null], color: "var(--sql-number)" },
  { tag: [tags.lineComment, tags.blockComment], color: "var(--sql-comment)", fontStyle: "italic" },
  { tag: tags.special(tags.name), color: "var(--sql-param)" },
  { tag: tags.operator, color: "var(--muted)" },
]);

export const editorLook = [
  syntaxHighlighting(highlight),
  EditorView.theme({
    "&": { height: "100%", fontSize: "var(--editor-font-size, 13px)", backgroundColor: "var(--panel)", color: "var(--text)" },
    ".cm-scroller": {
      fontFamily: 'ui-monospace, "SF Mono", "Cascadia Mono", Menlo, Consolas, monospace',
      lineHeight: "1.5",
    },
    ".cm-content": { caretColor: "var(--text)", userSelect: "text" },
    "&.cm-focused": { outline: "none" },
    ".cm-cursor": { borderLeftColor: "var(--text)" },
    ".cm-gutters": { backgroundColor: "var(--panel-2)", color: "var(--faint)", border: "none", borderRight: "1px solid var(--border)" },
    ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--hover) 60%, transparent)" },
    ".cm-activeLineGutter": { backgroundColor: "var(--hover)", color: "var(--muted)" },
    "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": {
      backgroundColor: "var(--selected) !important",
    },
    // A name a double click opens: the accent's colour, and underlined so
    // it is not read as a keyword, which is blue too
    ".cm-objectLink": {
      color: "var(--accent)",
      textDecoration: "underline dotted",
      textUnderlineOffset: "3px",
      textDecorationColor: "color-mix(in srgb, var(--accent) 60%, transparent)",
    },
    ".cm-objectLink:hover": { textDecorationStyle: "solid", textDecorationColor: "var(--accent)" },
    ".cm-matchingBracket": { backgroundColor: "var(--selected)", outline: "1px solid var(--accent)" },
    ".cm-tooltip": { backgroundColor: "var(--panel)", border: "1px solid var(--border)", boxShadow: "var(--shadow)" },
    ".cm-tooltip-autocomplete > ul > li[aria-selected]": { backgroundColor: "var(--selected)", color: "var(--text)" },
    // The list: kind, name, and what is known of it at the right
    ".cm-tooltip.cm-tooltip-autocomplete > ul": { minWidth: "22em", maxWidth: "min(60em, 90vw)", maxHeight: "18em" },
    ".cm-tooltip-autocomplete > ul > li": { display: "flex", alignItems: "baseline", gap: "0.75em", padding: "1px 8px" },
    ".cm-tooltip-autocomplete > ul > li.cm-completionMarked": { backgroundColor: "var(--selected)", color: "var(--text)" },
    // As wide as its longest word, never narrower than the shortest list's
    ".cm-completionKind": {
      flex: "none",
      minWidth: "5.5em",
      paddingRight: "0.8em",
      whiteSpace: "nowrap",
      fontSize: "11px",
      color: "var(--muted)",
    },
    ".cm-completionKind-table, .cm-completionKind-view": { color: "var(--sql-keyword)" },
    ".cm-completionKind-column": { color: "var(--sql-number)" },
    ".cm-completionKind-alias": { color: "var(--sql-param)" },
    ".cm-completionKind-join": { color: "var(--ok)" },
    ".cm-completionKind-procedure, .cm-completionKind-function, .cm-completionKind-package": { color: "var(--sql-type)" },
    ".cm-completionKind-generator, .cm-completionKind-exception, .cm-completionKind-domain": { color: "var(--sql-string)" },
    ".cm-completionLabel": { flex: "none" },
    ".cm-completionMatchedText": { textDecoration: "none", fontWeight: "700", color: "var(--accent)" },
    ".cm-completionDetail": {
      flex: "1",
      marginLeft: "1.5em",
      textAlign: "right",
      fontStyle: "normal",
      fontSize: "11px",
      color: "var(--faint)",
      overflow: "hidden",
      textOverflow: "ellipsis",
    },
    ".cm-panels": { backgroundColor: "var(--panel-2)", color: "var(--text)" },
    // Find and replace (Mod-f), in the app's own controls
    ".cm-panel.cm-search": {
      display: "flex",
      flexWrap: "wrap",
      alignItems: "center",
      gap: "4px 6px",
      padding: "6px 28px 6px 8px",
      fontSize: "12px",
    },
    ".cm-panel.cm-search br": { flexBasis: "100%", height: "0", content: '""' },
    ".cm-panel.cm-search .cm-textfield": {
      height: "24px",
      width: "16em",
      margin: "0",
      padding: "0 8px",
      fontSize: "12px",
      borderRadius: "4px",
      border: "1px solid var(--border)",
      backgroundColor: "var(--bg)",
      color: "var(--text)",
      outline: "none",
    },
    ".cm-panel.cm-search .cm-textfield:focus": { borderColor: "var(--accent)" },
    ".cm-panel.cm-search .cm-textfield::placeholder": { color: "var(--faint)" },
    ".cm-panel.cm-search .cm-button": {
      height: "24px",
      margin: "0",
      padding: "0 10px",
      fontSize: "12px",
      borderRadius: "4px",
      border: "1px solid var(--border)",
      backgroundImage: "none",
      backgroundColor: "var(--panel)",
      color: "var(--text)",
      textTransform: "capitalize",
    },
    ".cm-panel.cm-search .cm-button:hover": { backgroundColor: "var(--hover)" },
    ".cm-panel.cm-search label": {
      display: "inline-flex",
      alignItems: "center",
      gap: "4px",
      margin: "0 2px",
      fontSize: "12px",
      color: "var(--muted)",
    },
    ".cm-panel.cm-search input[type=checkbox]": { margin: "0", accentColor: "var(--accent)" },
    ".cm-panel.cm-search button[name=close]": {
      top: "6px",
      right: "8px",
      fontSize: "16px",
      lineHeight: "1",
      color: "var(--muted)",
      cursor: "pointer",
    },
    ".cm-panels.cm-panels-top": { borderBottom: "1px solid var(--border)" },
    ".cm-searchMatch": { backgroundColor: "color-mix(in srgb, var(--accent) 25%, transparent)" },
    ".cm-error-statement": { backgroundColor: "color-mix(in srgb, var(--danger) 14%, transparent)" },
    // The Script Executive's: the statement running, the ones that failed
    ".cm-gutterElement.cm-exe-running": { backgroundColor: "color-mix(in srgb, var(--accent) 30%, transparent)", color: "var(--fg)" },
    ".cm-gutterElement.cm-exe-failed": { backgroundColor: "color-mix(in srgb, var(--danger) 35%, transparent)", color: "var(--fg)" },
  }),
];
