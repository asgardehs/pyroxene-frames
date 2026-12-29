import {
  acceptCompletion, autocompletion, closeBrackets, closeBracketsKeymap, completionKeymap, startCompletion, type Completion,
  type CompletionContext, type CompletionResult,
} from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { xml } from "@codemirror/lang-xml";
import { yaml } from "@codemirror/lang-yaml";
import { bracketMatching, foldGutter, foldKeymap, HighlightStyle, indentOnInput, syntaxHighlighting } from "@codemirror/language";
import { lintGutter, lintKeymap, setDiagnostics, type Diagnostic } from "@codemirror/lint";
import { EditorState, type Extension, type Text } from "@codemirror/state";
import { drawSelection, EditorView, highlightActiveLine, highlightActiveLineGutter, keymap, lineNumbers } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import * as engine from "./engine";
import type { Sync } from "./sync";

const colours = HighlightStyle.define([
  { tag: [tags.tagName, tags.heading, tags.definition(tags.propertyName)], color: "var(--link)" },
  { tag: [tags.attributeName, tags.propertyName], color: "var(--care)" },
  { tag: [tags.attributeValue, tags.string], color: "var(--good)" },
  { tag: [tags.comment, tags.processingInstruction, tags.documentMeta, tags.angleBracket], color: "var(--quiet)" },
  { tag: [tags.heading, tags.strong], fontWeight: "bold" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.invalid, color: "var(--bad)" },
]);

function language(file: string): Extension {
  const extension = file.split(".").pop()?.toLowerCase() ?? "";
  if (["md", "markdown"].includes(extension)) return markdown();
  if (["yml", "yaml"].includes(extension)) return yaml();
  return extension === "toml" ? [] : xml();
}

/** Asks the engine what can go here. CodeMirror's own XML completion knows a list of elements, not a schema. */
function completions(sync: Sync) {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    const before = context.state.sliceDoc(Math.max(0, context.pos - 1), context.pos);
    if (!context.explicit && !/[<\w:."' /-]/.test(before)) return null;
    // an answer about an older text would be put in the wrong place
    await sync.settled();
    if (context.aborted) return null;
    const found = await engine.complete(sync.file, context.pos);
    if (!found || context.aborted || (found.onlyIfAsked && !context.explicit)) return null;
    // `<` belongs to what's replaced, but not to the name that's compared
    const mark = /^<\/?/.exec(context.state.sliceDoc(found.from, context.pos))?.[0].length ?? 0;
    return {
      from: found.from + mark,
      options: found.offers.map((offer): Completion => ({
        label: offer.label,
        type: { element: "type", attribute: "property", value: "constant", "end tag": "keyword" }[offer.kind],
        detail: offer.required ? "required" : undefined,
        info: offer.about ?? undefined,
        boost: offer.required ? 1 : 0,
        apply: (view, _completion, from, to) => {
          view.dispatch({
            changes: { from: from - mark, to, insert: offer.text },
            selection: { anchor: from - mark + offer.cursor },
            userEvent: "input.complete",
            scrollIntoView: true,
          });
          if (offer.kind === "attribute") startCompletion(view);
        },
      })),
      validFor: /^[\w:.-]*$/,
    };
  };
}

/** The editor's state for a file that was just opened. */
export function stateFor(text: string, sync: Sync, onChange: () => void, onSave: () => void): EditorState {
  const isXml = !/\.(md|markdown|ya?ml|toml)$/i.test(sync.file);
  return EditorState.create({
    doc: text,
    extensions: [
      lineNumbers(),
      foldGutter(),
      lintGutter(),
      history(),
      drawSelection(),
      indentOnInput(),
      bracketMatching(),
      closeBrackets(),
      highlightActiveLine(),
      highlightActiveLineGutter(),
      EditorView.lineWrapping,
      EditorView.contentAttributes.of({ "aria-label": "Source", spellcheck: "false" }),
      language(sync.file),
      syntaxHighlighting(colours),
      isXml ? autocompletion({ override: [completions(sync)], icons: false }) : [],
      keymap.of([
        { key: "Mod-s", run: () => (onSave(), true) },
        { key: "Tab", run: acceptCompletion },
        ...closeBracketsKeymap,
        ...completionKeymap,
        ...historyKeymap,
        ...foldKeymap,
        ...lintKeymap,
        ...defaultKeymap,
        indentWithTab,
      ]),
      EditorView.updateListener.of((update) => {
        if (!update.docChanged) return;
        sync.push(update.changes);
        onChange();
      }),
    ],
  });
}

/** The editor's place for a line and a column that counts characters. */
export function placeOf(doc: Text, [line, column]: [number, number]): number {
  const at = doc.line(Math.min(line, doc.lines));
  let units = 0;
  let count = 1;
  for (const character of at.text) {
    if (count++ >= column) break;
    units += character.length;
  }
  return at.from + units;
}

export function showProblems(view: EditorView, problems: engine.Problem[]) {
  const { doc } = view.state;
  const found = problems.map((p): Diagnostic => {
    const from = p.place ? placeOf(doc, p.place) : 0;
    const word = /^(<\/?)?[\p{L}\p{N}_:.-]+/u.exec(doc.sliceString(from, from + 200))?.[0].length ?? 1;
    return {
      from,
      to: Math.min(from + word, doc.length),
      severity: p.severity === "not-yet" ? "info" : p.severity,
      message: p.severity === "not-yet" ? `Not supported yet: ${p.message}` : p.message,
    };
  });
  view.dispatch(setDiagnostics(view.state, found));
}
