import type { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { useCallback, useEffect, useRef, useState } from "react";
import { placeOf, showProblems, stateFor } from "./editor";
import * as engine from "./engine";
import { Preview } from "./Preview";
import { Sync } from "./sync";

/** How long to wait after typing before the project is checked again. */
const PAUSE = 250;

interface Opened {
  sync: Sync;
  /** The editor's state while another file is shown, with its history. */
  state: EditorState;
}

export function App() {
  const [project, setProject] = useState<engine.Project | null>(null);
  const [file, setFile] = useState<string | null>(null);
  const [page, setPage] = useState<{ html: string; output: string } | null>(null);
  const [unsaved, setUnsaved] = useState<ReadonlySet<string>>(new Set());
  const [message, setMessage] = useState("");
  const place = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView>(null);
  const opened = useRef(new Map<string, Opened>());
  const current = useRef<string | null>(null);
  /** The name of the page in the preview. */
  const shown = useRef<string | null>(null);
  const timer = useRef(0);

  const attempt = useCallback(async (work: () => Promise<void>) => {
    try {
      await work();
    } catch (e) {
      setMessage(String(e));
    }
  }, []);

  /** Puts the problems in the editor, if they're about the text that's in it. */
  const mark = useCallback((of: engine.Project) => {
    const at = current.current;
    const sync = at ? opened.current.get(at)?.sync : undefined;
    if (!view.current || !sync?.isSettled || of.versions[sync.file] !== sync.version) return;
    showProblems(view.current, of.problems.filter((p) => p.file === sync.file));
  }, []);

  const showPage = useCallback(async (of: string, name: string | null) => {
    const found = await engine.preview(of, name);
    if (of !== current.current) return;
    shown.current = found?.output ?? null;
    setPage(found);
  }, []);

  const refresh = useCallback(() => attempt(async () => {
    const at = current.current;
    if (at) await opened.current.get(at)?.sync.settled();
    const found = await engine.check();
    setProject(found);
    mark(found);
    if (at) await showPage(at, shown.current);
  }), [attempt, mark, showPage]);

  const saveFile = useCallback((name: string) => attempt(async () => {
    await opened.current.get(name)?.sync.settled();
    await engine.save(name);
    // something may have been typed since
    if (opened.current.get(name)?.sync.isSettled) setUnsaved((all) => new Set([...all].filter((f) => f !== name)));
    setMessage("Saved");
  }), [attempt]);

  const show = useCallback((name: string, { page = null, at = null }: { page?: string | null; at?: [number, number] | null } = {}) => attempt(async () => {
    const editor = view.current;
    if (!editor) return;
    let next = opened.current.get(name);
    if (!next) {
      const { text, version, changed } = await engine.openFile(name);
      const sync = new Sync(name, version, setMessage);
      const onChange = () => {
        setUnsaved((all) => (all.has(name) ? all : new Set(all).add(name)));
        setMessage("");
        clearTimeout(timer.current);
        timer.current = window.setTimeout(refresh, PAUSE);
      };
      next = { sync, state: stateFor(text, sync, onChange, () => saveFile(name)) };
      opened.current.set(name, next);
      if (changed) setUnsaved((all) => new Set(all).add(name));
    }
    if (current.current !== name) {
      const before = current.current ? opened.current.get(current.current) : undefined;
      if (before) before.state = editor.state;
      editor.setState(next.state);
      current.current = name;
      setFile(name);
      setProject((of) => (of && mark(of), of));
      await showPage(name, page);
    } else if (page && page !== shown.current) await showPage(name, page);
    if (at) {
      const anchor = placeOf(editor.state.doc, at);
      editor.dispatch({ selection: { anchor }, effects: EditorView.scrollIntoView(anchor, { y: "center" }) });
    }
    editor.focus();
  }), [attempt, mark, refresh, saveFile, showPage]);

  const start = useCallback((found: engine.Project | null) => {
    if (!found) return;
    clearTimeout(timer.current);
    opened.current.clear();
    current.current = null;
    setProject(found);
    setUnsaved(new Set());
    setFile(null);
    setPage(null);
    setMessage("");
    const first = found.pages[0]?.file ?? found.root;
    if (first) void show(first);
  }, [show]);

  useEffect(() => {
    const editor = new EditorView({ parent: place.current! });
    view.current = editor;
    void attempt(async () => start(await engine.firstProject()));
    if (import.meta.env.MODE === "measure") void import("./measure").then((m) => m.measure(() => view.current!, () => current.current));
    return () => editor.destroy();
  }, [attempt, start]);

  const count = (severity: engine.Problem["severity"]) => project?.problems.filter((p) => p.severity === severity).length ?? 0;
  const name = file && project ? file.slice(file.startsWith(project.folder) ? project.folder.length + 1 : 0) : "";

  return (
    <>
      <header>
        <button onClick={() => attempt(async () => start(await engine.chooseProject()))}>Open…</button>
        <button disabled={!file || !unsaved.has(file)} onClick={() => file && saveFile(file)}>Save</button>
        <strong>{project ? `${project.title} (${project.format})` : "Pyroxene Frames"}</strong>
        <span className="file">{name}{file && unsaved.has(file) ? " •" : ""}</span>
        <span role="status">{message}</span>
      </header>
      <main className={project ? "" : "empty"}>
        <nav aria-label="Topics">
          {project?.root && (
            <button className="root" aria-current={file === project.root && !page} onClick={() => show(project.root!)}>
              {project.root.split(/[\\/]/).pop()}
            </button>
          )}
          {project && <Tree entries={project.tree} page={page?.output} unsaved={unsaved} onOpen={(of, name) => show(of, { page: name })} />}
        </nav>
        <div ref={place} className="editor" />
        <Preview page={page} onLink={(to) => {
          if ("address" in to) return setMessage(`Links to other places aren't opened from here: ${to.address}`);
          const target = project?.pages.find((p) => p.output === to.page)?.file;
          if (target) void show(target, { page: to.page });
        }} />
      </main>
      {project && (
        <section aria-label="Problems" className="problems">
          <h2>{count("error")} errors, {count("warning")} warnings, {count("not-yet")} not supported</h2>
          <ul>
            {project.problems.slice(0, 500).map((p, i) => (
              <li key={i}>
                <button className={p.severity} onClick={() => show(p.file, { at: p.place })}>
                  <span>{p.shown}{p.place && `:${p.place[0]}:${p.place[1]}`}</span> {p.message}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </>
  );
}

function Tree({ entries, page, unsaved, onOpen }: {
  entries: engine.Entry[];
  page: string | undefined;
  unsaved: ReadonlySet<string>;
  onOpen: (file: string, page: string | null) => void;
}) {
  return (
    <ul>
      {entries.map((e, i) => (
        <li key={i}>
          {e.kind === "page" && e.file ? (
            <button aria-current={page === e.page} onClick={() => onOpen(e.file!, e.page)}>{e.title}{unsaved.has(e.file) ? " •" : ""}</button>
          ) : (
            <span className={e.kind}>{e.title}</span>
          )}
          {e.children.length > 0 && <Tree entries={e.children} page={page} unsaved={unsaved} onOpen={onOpen} />}
        </li>
      ))}
    </ul>
  );
}
