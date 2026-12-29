// Only in a build with `--mode measure`: types into the open file by itself, and gives the figures to src/measure.rs.
import type { EditorView } from "@codemirror/view";
import { invoke } from "@tauri-apps/api/core";
import * as engine from "./engine";

const frame = () => new Promise<number>((done) => requestAnimationFrame(done));
const pause = (ms: number) => new Promise((done) => setTimeout(done, ms));

/** The middle, the slowest twentieth and the slowest, in milliseconds. */
function sum(times: number[]) {
  const sorted = [...times].sort((a, b) => a - b);
  const at = (part: number) => Math.round((sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * part))] ?? 0) * 10) / 10;
  return { middle: at(0.5), slow: at(0.95), slowest: at(1) };
}

export async function measure(view: () => EditorView, file: () => string | null) {
  while (!file()) await pause(5);
  await frame();
  await frame();
  const startup = Math.round(await invoke<number>("since_start"));
  await pause(1500);
  await invoke("measured", { figures: { startup, text: view().state.doc.length, lines: view().state.doc.lines }, last: false });

  const editor = view();
  const { doc } = editor.state;
  const places = [doc.line(Math.min(20, doc.lines)).from, doc.line(Math.ceil(doc.lines / 2)).from, doc.line(doc.lines - 2).from];
  const work: number[] = [];
  const shown: number[] = [];
  for (const place of places) {
    editor.dispatch({ selection: { anchor: place }, scrollIntoView: true });
    await pause(400);
    for (const key of "The quick brown fox jumps over the dog. ") {
      const head = editor.state.selection.main.head;
      const before = performance.now();
      editor.dispatch({ changes: { from: head, insert: key }, selection: { anchor: head + 1 }, userEvent: "input.type", scrollIntoView: true });
      work.push(performance.now() - before);
      await frame();
      // the frame has been drawn when the next task runs
      await new Promise((done) => { const c = new MessageChannel(); c.port1.onmessage = done; c.port2.postMessage(0); });
      shown.push(performance.now() - before);
      await pause(30);
    }
  }
  await pause(3000);

  const time = async (what: () => Promise<unknown>, times: number) => {
    const all: number[] = [];
    for (let i = 0; i < times; i++) {
      const before = performance.now();
      await what();
      all.push(performance.now() - before);
    }
    return sum(all);
  };
  const name = file()!;
  const inBody = /<(p|para)>/.exec(editor.state.doc.sliceString(0, 1e7))!;
  const figures = {
    typing: { work: sum(work), shown: sum(shown) },
    completion: await time(() => engine.complete(name, inBody.index), 10),
    check: await time(() => engine.check(), 5),
    preview: await time(() => engine.preview(name, null), 5),
  };
  await invoke("measured", { figures, last: true });
}
