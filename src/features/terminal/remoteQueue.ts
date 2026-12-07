// The small, Tauri-free parts of a terminal on another computer (ptyBackend.ts): the ordered write
// queue, the reconnect delay and what a re-attach has to show. Kept apart so
// `node --experimental-strip-types --test scripts/remote-queue.test.mjs` can check them.

/** Most characters sent in one `pty_write` when keys are joined (a huge paste goes in several, in order). */
export const MAX_JOIN = 64 * 1024;

/** One write in flight per terminal. The other computer runs every call in its own task, so two quick
 *  calls can arrive swapped; instead the next one waits for the answer of the one before, and the keys
 *  typed meanwhile go out together in it: in order, and fewer calls on a slow path. */
export class WriteQueue {
  private q = new Map<string, { busy: boolean; pending: string; waiters: { len: number; ok: () => void; fail: (e: unknown) => void }[] }>();

  private send: (id: string, data: string) => Promise<void>;

  constructor(send: (id: string, data: string) => Promise<void>) {
    this.send = send;
  }

  /** Resolves when `data` has been delivered (or rejects when the call it went in failed). */
  write(id: string, data: string): Promise<void> {
    if (!data) return Promise.resolve();
    let s = this.q.get(id);
    if (!s) this.q.set(id, (s = { busy: false, pending: "", waiters: [] }));
    return new Promise<void>((ok, fail) => {
      s.pending += data;
      s.waiters.push({ len: data.length, ok, fail });
      if (!s.busy) void this.pump(id);
    });
  }

  /** Forget what is waiting for `id` (its terminal is gone); the waiters are rejected. */
  clear(id: string, why: unknown = new Error("closed")) {
    const s = this.q.get(id);
    if (!s) return;
    this.q.delete(id);
    s.waiters.forEach((w) => w.fail(why));
    s.pending = "";
    s.waiters = [];
  }

  private async pump(id: string) {
    const s = this.q.get(id);
    if (!s) return;
    s.busy = true;
    while (s.pending && this.q.get(id) === s) {
      let n = Math.min(s.pending.length, MAX_JOIN);
      // not between the halves of a surrogate pair
      if (n < s.pending.length) {
        const c = s.pending.charCodeAt(n - 1);
        if (c >= 0xd800 && c <= 0xdbff) n--;
      }
      const chunk = s.pending.slice(0, n);
      s.pending = s.pending.slice(n);
      // the waiters whose data is entirely in this chunk are answered with it; one that was cut
      // keeps the length that is left
      const mine: typeof s.waiters = [];
      let left = n;
      while (s.waiters.length && s.waiters[0].len <= left) {
        left -= s.waiters[0].len;
        mine.push(s.waiters.shift()!);
      }
      if (left > 0 && s.waiters.length) s.waiters[0].len -= left;
      try {
        await this.send(id, chunk);
        mine.forEach((w) => w.ok());
      } catch (e) {
        // the rest would arrive with a hole before it: fail it too
        const rest = s.waiters.splice(0);
        s.pending = "";
        [...mine, ...rest].forEach((w) => w.fail(e));
      }
    }
    s.busy = false;
    if (this.q.get(id) === s && !s.pending) this.q.delete(id);
  }
}

/** Delay before reconnect attempt `n` (0-based): 1 s, doubling, at most 30 s. */
export function backoffMs(n: number): number {
  return Math.min(30_000, 1000 * 2 ** Math.max(0, n));
}

/** After a reconnect: the bytes of `snapshot` (the end of the terminal's output, which ended at
 *  byte `end`) that this tab hasn't shown, given it showed everything up to `seen`. `null`: the
 *  snapshot doesn't reach back that far (the other computer keeps a limited scrollback) or `seen` is
 *  unknown: the caller redraws from the whole snapshot. */
export function missedTail(snapshot: Uint8Array, end: number, seen: number): Uint8Array | null {
  if (seen < 0) return null;
  if (seen >= end) return snapshot.subarray(snapshot.length);
  const missed = end - seen;
  return snapshot.length >= missed ? snapshot.subarray(snapshot.length - missed) : null;
}
