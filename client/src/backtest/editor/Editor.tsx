import { useEffect, useRef } from "react";
import { basicSetup } from "codemirror";
import { python } from "@codemirror/lang-python";
import { Compartment, EditorState, type Extension } from "@codemirror/state";
import { Decoration, EditorView, keymap } from "@codemirror/view";
import { indentUnit } from "@codemirror/language";
import { indentWithTab } from "@codemirror/commands";
import { deskEditorTheme } from "./theme";

type Props = {
  /** file identity: a new name starts a fresh editor state (own undo history) */
  name: string;
  code: string;
  onChange: (code: string) => void;
  /** a failed run's line, marked red */
  errorLine?: number;
  /** scroll to + select this line whenever `n` changes */
  jump: { line: number; n: number } | null;
  /** per-file extensions (language server) */
  extra?: Extension;
};

/** CodeMirror 6, Python. The store owns the text; outside changes (reload from disk) replace the doc. */
export function Editor({ name, code, onChange, errorLine, jump, extra }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const errorMark = useRef(new Compartment());
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

  useEffect(() => {
    const v = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: code,
        extensions: [
          basicSetup,
          keymap.of([indentWithTab]),
          python(),
          indentUnit.of("    "),
          deskEditorTheme,
          errorMark.current.of([]),
          EditorView.contentAttributes.of({ "aria-label": `${name}.py` }),
          EditorView.updateListener.of((u) => u.docChanged && onChangeRef.current(u.state.doc.toString())),
          extra ?? [],
        ],
      }),
    });
    view.current = v;
    return () => {
      v.destroy();
      view.current = null;
    };
    // code is synced below; a new name/extra = a new file
  }, [name, extra]);

  useEffect(() => {
    const v = view.current;
    if (v && v.state.doc.toString() !== code) v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: code } });
  }, [code]);

  useEffect(() => {
    const v = view.current;
    if (!v) return;
    const line = errorLine && errorLine <= v.state.doc.lines ? v.state.doc.line(errorLine) : null;
    const marks = line ? EditorView.decorations.of(Decoration.set([Decoration.line({ class: "cm-error-line" }).range(line.from)])) : [];
    v.dispatch({ effects: errorMark.current.reconfigure(marks) });
  }, [errorLine, name, extra]);

  useEffect(() => {
    const v = view.current;
    if (!v || !jump || jump.line > v.state.doc.lines) return;
    const line = v.state.doc.line(jump.line);
    v.dispatch({ selection: { anchor: line.from, head: line.to }, effects: EditorView.scrollIntoView(line.from, { y: "center" }) });
    v.focus();
  }, [jump]);

  return <div ref={host} className="h-full min-h-0 overflow-hidden [&_.cm-editor]:h-full" />;
}
