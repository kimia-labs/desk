import { EditorView } from "@codemirror/view";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";
import { NEG, POS, UP, WARN } from "@/widgets/chart/colors";

// Desk colours for CodeMirror (index.css tokens; greys = Tailwind neutral). Dark only.
const N100 = "#f5f5f5";
const N300 = "#d4d4d4";
const N400 = "#a3a3a3";
const N500 = "#737373";
const N700 = "#404040";
const YELLOW = "#e0c43a";

const view = EditorView.theme(
  {
    "&": { height: "100%", color: N100, backgroundColor: "transparent", fontSize: "12.5px" },
    ".cm-scroller": { fontFamily: "var(--font-mono)", lineHeight: "1.6" },
    ".cm-content": { caretColor: UP, padding: "8px 0" },
    ".cm-cursor, .cm-dropCursor": { borderLeftColor: UP, borderLeftWidth: "2px" },
    "&.cm-focused": { outline: "none" },
    "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection": { backgroundColor: "rgb(76 155 232 / 28%)" },
    ".cm-activeLine": { backgroundColor: "rgb(255 255 255 / 3%)" },
    ".cm-gutters": { backgroundColor: "transparent", color: N500, border: "none" },
    ".cm-activeLineGutter": { backgroundColor: "transparent", color: N300 },
    ".cm-lineNumbers .cm-gutterElement": { padding: "0 10px 0 14px" },
    ".cm-foldGutter .cm-gutterElement": { color: N500 },
    ".cm-matchingBracket": { backgroundColor: "rgb(255 255 255 / 10%)", outline: "none" },
    ".cm-searchMatch": { backgroundColor: "rgb(224 164 58 / 25%)" },
    ".cm-panels": { backgroundColor: "#262626", color: N100, borderColor: N700 },
    ".cm-tooltip": { backgroundColor: "#404040", border: "none", borderRadius: "10px", color: N100, overflow: "hidden" },
    ".cm-tooltip-hover, .cm-tooltip-section, .cm-completionInfo": { padding: "6px 10px", maxWidth: "460px" },
    ".cm-tooltip-autocomplete > ul > li[aria-selected]": { backgroundColor: "rgb(76 155 232 / 30%)", color: N100 },
    ".cm-completionDetail": { color: N400, fontStyle: "normal" },
    // a failed run's line
    ".cm-error-line": { backgroundColor: "rgb(229 83 75 / 14%)", boxShadow: `inset 2px 0 0 ${NEG}` },
    ".cm-lintRange-error": { backgroundImage: "none", textDecoration: `underline wavy ${NEG}`, textUnderlineOffset: "3px" },
    ".cm-lintRange-warning": { backgroundImage: "none", textDecoration: `underline wavy ${WARN}`, textUnderlineOffset: "3px" },
  },
  { dark: true },
);

const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.definitionKeyword, t.moduleKeyword, t.operatorKeyword], color: UP },
  { tag: [t.string, t.special(t.string)], color: POS },
  { tag: [t.number, t.bool, t.null], color: WARN },
  { tag: [t.comment, t.lineComment, t.docString], color: N500, fontStyle: "italic" },
  { tag: [t.function(t.definition(t.variableName)), t.definition(t.className)], color: N100, fontWeight: "600" },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: N300 },
  { tag: [t.meta, t.annotation], color: YELLOW },
  { tag: [t.operator, t.punctuation, t.bracket], color: N400 },
  { tag: t.self, color: UP, fontStyle: "italic" },
]);

export const deskEditorTheme = [view, syntaxHighlighting(highlight)];
