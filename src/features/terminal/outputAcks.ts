// How far a terminal tab got with its output, told to the backend (`pty_ack`): it keeps at most 2 MB
// on its way to a window (src-tauri/src/claude/flow.rs), so a window that stalls doesn't pile up
// terminal output in memory, and a program that prints faster than the tab draws waits for it.

/** Say it once per this many bytes (well under flow.rs `LOW`): not one call per chunk. */
export const ACK_STEP = 128 * 1024;
/** Received output counts as taken while xterm has at most this much left to draw. Not only once it's
 *  drawn: a hidden window draws very slowly, and the program shouldn't wait for that. */
export const MAX_UNDRAWN = 4 * 1024 * 1024;

/** Tells the backend whether the page is hidden (`pty_hidden`, flow.rs: the program doesn't wait for a
 *  hidden one), now and on every change. One call after the other: two sent at once may be taken in
 *  either order. Returns what stops it. */
export function followHidden(
  doc: Pick<Document, "hidden" | "addEventListener" | "removeEventListener">,
  tell: (hidden: boolean) => Promise<unknown>,
): () => void {
  let last: Promise<unknown> = Promise.resolve();
  const say = () => {
    const hidden = doc.hidden;
    last = last.then(() => tell(hidden)).catch(() => {});
  };
  say();
  doc.addEventListener("visibilitychange", say);
  return () => doc.removeEventListener("visibilitychange", say);
}

export class OutputAcks {
  private readonly send: (end: number) => void;
  private undrawn = 0;
  private end = 0;
  private said = 0;

  constructor(send: (end: number) => void) { this.send = send; }

  /** The tab shows the terminal from here (0: from its start; a snapshot's end). */
  start(end: number) {
    this.end = Math.max(this.end, end);
    this.said = this.end;
    this.send(this.end);
  }

  /** A chunk arrived and was handed to xterm (`end`: bytes the terminal had output then). */
  received(bytes: number, end: number | undefined) {
    this.undrawn += bytes;
    if (end !== undefined) this.end = Math.max(this.end, end);
    this.say();
  }

  /** xterm has drawn a chunk. */
  drawn(bytes: number) {
    this.undrawn -= bytes;
    this.say();
  }

  private say() {
    if (this.undrawn > MAX_UNDRAWN || this.end - this.said < ACK_STEP) return;
    this.said = this.end;
    this.send(this.end);
  }
}
