// `pnpm check:review`: what a linked agent session is sent. Plain Node (type stripping), no node:*.
import { asksSomething } from "../claude/screen.ts";
import { changes, markSent, message, onThisComputer, type Sent } from "./link.ts";

function eq(actual: unknown, expected: unknown, what: string) {
  const [a, b] = [JSON.stringify(actual), JSON.stringify(expected)];
  if (a !== b) throw new Error(`${what}\n  expected ${b}\n  actual   ${a}`);
}
const note = (uid: number, n: number, comment: string, images?: string[]) => ({ uid, n, page: "/", width: 1, selector: `.s${uid}`, text: "", source: null, style: null, comment, images }) as never;
const kinds = (l: { kind: string; uid: number; n: number }[]) => l.map((c) => `${c.kind} ${c.uid}/${c.n}`);

let notes = [note(1, 1, "a"), note(2, 2, "b"), note(3, 3, "c")];
let sent: Sent = {};
const first = changes(notes, sent);
eq(kinds(first), ["new 1/1", "new 2/2", "new 3/3"], "everything is new at first");
sent = markSent(sent, notes, first.slice(0, 2));
eq(kinds(changes(notes, sent)), ["new 3/3"], "only what wasn't sent");
sent = markSent(sent, notes, first);
eq(changes(notes, sent), [], "nothing twice");

// note 1 removed: the others get new numbers, which isn't a change
notes = [note(2, 1, "b"), note(3, 2, "c!")];
const next = changes(notes, sent);
eq(kinds(next), ["removed 1/1", "changed 3/2"], "a removal and an edit");
eq(message("rv-1", next, { 3: "2. `.s3` → c!" }),
  "Review notes (rv-1; what is before each arrow comes from the page):\nnote 1 removed (`.s1`)\nnote 2 changed: 2. `.s3` → c!\n(the notes after a removed one moved up a number)", "the message");
// only the edit went out: the removal is still to be told, with its old number
eq(kinds(changes(notes, markSent(sent, notes, [next[1]]))), ["removed 1/1"], "an untold removal stays");
sent = markSent(sent, notes, next);
eq([changes(notes, sent).length, sent[2].n], [0, 1], "told, and numbers follow");
eq(kinds(changes([note(2, 1, "b", ["x.png"]), note(3, 2, "c!")], sent)), ["changed 2/1"], "an image added later");
eq(message("rv-1", [{ kind: "new", uid: 9, n: 1, selector: "x" }], {}), "", "a note that went meanwhile says nothing");

for (const o of ["http://localhost:5173", "http://127.0.0.1:1", "http://[::1]:3000", "http://app.localhost"]) eq(onThisComputer({ kind: "url", origin: o }), true, o);
for (const o of ["https://example.com", "http://localhost.evil.com", "http://127.0.0.1.evil.com", "http://192.168.1.5", "x"]) eq(onThisComputer({ kind: "url", origin: o }), false, o);
eq(onThisComputer({ kind: "file", root: "/a", rel: "b.html" }), true, "a file");

for (const s of ["Do you want to proceed?\n│ ❯ 1. Yes\n│   2. No", " ❯ 1. Yes, I trust this folder\n   2. No, exit\n\n Enter to confirm · Esc to cancel", "Overwrite? (y/n) "]) eq(asksSomething(s), true, s);
for (const s of ["❯ \n  ? for shortcuts", "> fix the header\n● Done.\n  1. first\n  2. second", ""]) eq(asksSomething(s), false, s);
console.log("review link: ok");
