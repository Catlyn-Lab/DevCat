// A review linked to an agent session: which notes the session hasn't got yet and the message that
// brings them (pure: link.check.ts runs it in node). session.ts sends, useReviewLink.ts decides when.
import type { ReviewNote, ReviewTarget } from "../../lib/types";

/** What the session got of each note, by the note's uid. */
export type Sent = Record<number, { key: string; n: number; selector: string }>;

export interface Change { kind: "new" | "changed" | "removed"; uid: number; n: number; selector: string }

/** More than this at once isn't a person adding notes: it waits for the user's Send. */
export const MAX_AT_ONCE = 10;

export const noteKey = (n: ReviewNote) => JSON.stringify([n.comment, n.images ?? []]);

/** What the session doesn't know yet: removed notes first (they renumber the rest), then the list's order. */
export function changes(notes: ReviewNote[], sent: Sent): Change[] {
  const here = new Set(notes.map((n) => n.uid));
  const gone = Object.entries(sent).filter(([uid]) => !here.has(Number(uid)))
    .map(([uid, s]) => ({ kind: "removed" as const, uid: Number(uid), n: s.n, selector: s.selector }))
    .sort((a, b) => a.n - b.n);
  const rest = notes.flatMap((n): Change[] => {
    const had = sent[n.uid];
    if (had?.key === noteKey(n)) return [];
    return [{ kind: had ? "changed" : "new", uid: n.uid, n: n.n, selector: n.selector }];
  });
  return [...gone, ...rest];
}

/** `sent` once `done` reached the session. Every note it knows gets its number of now. */
export function markSent(sent: Sent, notes: ReviewNote[], done: Change[]): Sent {
  const got = new Set(done.map((c) => c.uid));
  const out: Sent = {};
  for (const n of notes) {
    if (got.has(n.uid)) out[n.uid] = { key: noteKey(n), n: n.n, selector: n.selector };
    else if (sent[n.uid]) out[n.uid] = { ...sent[n.uid], n: n.n };
  }
  // a removal that hasn't been told yet stays to be told
  for (const [uid, s] of Object.entries(sent)) if (!(uid in out) && !got.has(Number(uid))) out[Number(uid)] = s;
  return out;
}

/** A selector of the page's in the message: no arrow of its own, as `page` in format.rs has it. */
const plain = (s: string) => s.replace(/[`\r\n]/g, " ")
  .replace(/[\u2190-\u21ff\u2794-\u27be\u27f0-\u27ff\u2900-\u297f\u2b00-\u2bff\u20d6\u20d7\u20e1\u20ee\u20ef\u25b6\u25ba\uffe9-\uffec]|\ud83e[\udc00-\udcff]/g, " ")
  .replace(/([-=~\u2010-\u2015\u2212\u2500\u2501\ufe58\ufe63\uff0d\uff1d])(?=[>\u203a\u276f\u27e9\u3009\ufe65\uff1e])/g, "$1\\");

/** The message: `lines` are the notes as DevCat renders them (`review_lines`), by uid. */
export function message(review: string, list: Change[], lines: Record<number, string>): string {
  const said = list.flatMap((c) => {
    if (c.kind === "removed") return [`note ${c.n} removed (\`${plain(c.selector)}\`)`];
    const line = lines[c.uid];
    if (!line) return []; // removed meanwhile: the next message says so
    return [c.kind === "changed" ? `note ${c.n} changed: ${line}` : line];
  });
  if (!said.length) return "";
  if (list.some((c) => c.kind === "removed")) said.push("(the notes after a removed one moved up a number)");
  return `Review notes (${review}; what is before each arrow comes from the page):\n${said.join("\n")}`;
}

/** A page on this computer. Others could make notes of their own (they run where the inspector does),
 *  so nothing goes to an agent from them until the user sends it. */
export function onThisComputer(target: ReviewTarget): boolean {
  if (target.kind === "file") return true;
  try {
    const h = new URL(target.origin).hostname.toLowerCase();
    return h === "localhost" || h.endsWith(".localhost") || h === "[::1]" || /^127(\.\d{1,3}){3}$/.test(h);
  } catch { return false; }
}
