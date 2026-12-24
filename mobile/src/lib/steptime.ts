// How long a chat's running step has run. Its start is the transcript entry's time, written by the
// computer's clock; the phone's may differ, so a time that can't be right gives way to when the
// phone first saw the step.
// No runtime imports: `pnpm mobile:check-live` checks it with plain node.

/** No step is still running after this long: such a time is another clock's, or another day's. */
const LONGEST = 24 * 3_600_000;
const firstSeen = new Map<string, number>();

/** When step `id` started, on the phone's clock. `at`: its entry's `timestamp`, when it has one. */
export function stepSince(id: string, at: unknown, now = Date.now()): number {
  let seen = firstSeen.get(id);
  if (seen === undefined) {
    firstSeen.set(id, (seen = now));
    if (firstSeen.size > 2000) firstSeen.delete(firstSeen.keys().next().value!);
  }
  const t = typeof at === "string" ? Date.parse(at) : NaN;
  return t <= seen && seen - t < LONGEST ? t : seen;
}

/** Where a running step's time counts from: not before a permission was answered (`notBefore`), for
 *  the step that waited for it. A helper's step runs on while another of its steps is asked about. */
export const countsFrom = (since: number, notBefore: number, helper: boolean) => (helper ? since : Math.max(since, notBefore));

/** "45s", "3m 05s", "1h 02m": the second figure keeps two digits, so the row doesn't move as it ticks. */
export function elapsed(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const two = (n: number) => String(n).padStart(2, "0");
  if (s < 60) return `${s}s`;
  return s < 3600 ? `${Math.floor(s / 60)}m ${two(s % 60)}s` : `${Math.floor(s / 3600)}h ${two(Math.floor(s / 60) % 60)}m`;
}
