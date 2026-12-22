// `pnpm check:freeze`: what a terminal tab tells the backend about its output (./outputAcks.ts), and
// which file tabs stay loaded (../files/keepLoaded.ts). Runs under plain Node (type stripping).
import { toUnload, MAX_FILES, MAX_HTML, type FileTab } from "../files/keepLoaded.ts";
import { ACK_STEP, followHidden, MAX_UNDRAWN, OutputAcks } from "./outputAcks.ts";

function eq(actual: unknown, expected: unknown, what: string) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}\n  expected ${e}\n  actual   ${a}`);
}

// --- acks
{
  const said: number[] = [];
  const a = new OutputAcks((end) => said.push(end));
  a.start(0);
  eq(said, [0], "a tab says at once that it answers");
  a.received(1000, 1000);
  eq(said, [0], "not for every chunk");
  a.received(ACK_STEP, ACK_STEP + 1000);
  eq(said, [0, ACK_STEP + 1000], "once per step");
  a.start(5_000_000);
  a.received(10, 4_000_000);
  eq(said[said.length - 1], 5_000_000, "never backwards after a snapshot");
}
{
  // xterm falls behind: no more acks, until it has drawn enough
  const said: number[] = [];
  const a = new OutputAcks((end) => said.push(end));
  a.start(0);
  const chunk = 16 * 1024;
  let end = 0;
  for (; end < MAX_UNDRAWN * 2;) a.received(chunk, (end += chunk));
  eq(said[said.length - 1], MAX_UNDRAWN, "stops at what xterm may hold");
  for (let left = end; left > MAX_UNDRAWN; left -= chunk) a.drawn(chunk);
  eq(said[said.length - 1], end, "goes on once it's drawn, with no further output");
}

// --- a hidden page
{
  const doc = Object.assign(new EventTarget(), { hidden: false });
  const told: boolean[] = [];
  const stop = followHidden(doc, async (h) => void told.push(h));
  const change = async (hidden: boolean) => {
    doc.hidden = hidden;
    doc.dispatchEvent(new Event("visibilitychange"));
    await new Promise((r) => setTimeout(r));
  };
  await change(true);
  await change(false);
  eq(told, [false, true, false], "told at once and on every change, in order");
  stop();
  await change(true);
  eq(told.length, 3, "not after it stopped");
}

// --- file tabs
{
  const tab = (id: string, o: Partial<FileTab> = {}): FileTab => ({ id, html: false, dirty: false, visible: false, ...o });
  const many = (n: number, o: Partial<FileTab> = {}) => Array.from({ length: n }, (_, i) => tab(`f${i}`, o));
  // f0 was shown last, then f1…
  const order = many(40).map((t) => t.id);
  eq(toUnload(many(MAX_FILES), order), [], "as many as fit stay");
  eq(toUnload(many(MAX_FILES + 2), order), [`f${MAX_FILES}`, `f${MAX_FILES + 1}`], "the ones not shown for longest go");
  const held = many(MAX_FILES + 3);
  held[MAX_FILES] = tab(`f${MAX_FILES}`, { dirty: true });
  held[MAX_FILES + 1] = tab(`f${MAX_FILES + 1}`, { visible: true });
  eq(toUnload(held, order), [`f${MAX_FILES + 2}`, `f${MAX_FILES - 1}`, `f${MAX_FILES - 2}`].sort(), "never unsaved edits or a tab on screen: older clean ones go instead");
  eq(toUnload(many(30, { dirty: true }), order), [], "all unsaved: all stay");
  eq(toUnload(many(MAX_HTML + 1, { html: true }), order), [`f${MAX_HTML}`], "HTML pages: fewer");
  eq(toUnload([tab("new"), ...many(MAX_FILES)], order), ["new"], "a tab never shown yet is the first to wait");
}
console.log("ok");
