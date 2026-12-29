import type { ChangeSet } from "@codemirror/state";
import * as engine from "./engine";

/**
 * Sends one file's changes to the engine, one step at a time and in order. What's typed while a step is on its way is
 * put together in the next one.
 */
export class Sync {
  private waiting: ChangeSet | null = null;
  private sending: Promise<void> | null = null;
  /** Set when the two texts no longer agree. Nothing is sent after that. */
  failed: string | null = null;

  constructor(
    readonly file: string,
    public version: number,
    private readonly onFail: (message: string) => void,
  ) {}

  push(changes: ChangeSet) {
    if (this.failed) return;
    this.waiting = this.waiting ? this.waiting.compose(changes) : changes;
    this.sending ??= this.send().finally(() => (this.sending = null));
  }

  private async send() {
    while (this.waiting) {
      const step = this.waiting;
      this.waiting = null;
      const changes: engine.Change[] = [];
      step.iterChanges((from, to, _a, _b, text) => changes.push({ from, to, text: text.toString() }));
      try {
        this.version = await engine.change(this.file, this.version, changes, step.newLength);
      } catch (e) {
        this.failed = String(e);
        this.waiting = null;
        this.onFail(this.failed);
      }
    }
  }

  /** Waits until the engine has everything that was typed. */
  async settled() {
    while (this.sending) await this.sending;
    if (this.failed) throw this.failed;
  }

  get isSettled() {
    return this.sending === null && this.waiting === null;
  }
}
