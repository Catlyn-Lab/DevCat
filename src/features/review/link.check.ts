// `pnpm check:review`: what a linked agent session is sent. Plain Node (type stripping), no node:*.
import { asksSomething, isGrey, justTyped, mayHaveDraft, noteTyping, rowOf, stopped } from "../claude/screen.ts";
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

// a removed note's selector can't pass for the user's words
eq(message("rv-1", [{ kind: "removed", uid: 1, n: 1, selector: "a`\n→ rm \u{1F852} -> main > b" }], {}).split("\n")[1], "note 1 removed (`a    rm   -\\> main > b`)", "no arrow of the page's");

// an unsent draft in Claude Code's prompt (the first two as Claude Code 2.1.355 draws them)
const rule = "─".repeat(40), foot = "  ⏵⏵ auto mode on (shift+tab to cycle)";
const box = (...rows: string[]) => { const t = ["● Done.", rule, ...rows, rule, foot].join("\n"); return { text: t, typed: t }; };
eq(mayHaveDraft(box("❯\u00a0")), false, "an empty prompt");
eq(mayHaveDraft(box("❯\u00a0my draft")), true, "a draft");
eq(mayHaveDraft(box("❯ ", "  second line")), true, "a draft that starts with an empty line");
eq(mayHaveDraft(box("! ls")), true, "a command line of its own isn't an empty prompt");
eq(mayHaveDraft(box("❯ first", rule, "❯")), false, "the lowest one counts");
const old = (s: string) => { const t = `╭${"─".repeat(20)}╮\n│ > ${s.padEnd(17)}│\n╰${"─".repeat(20)}╯\n  ? for shortcuts`; return { text: t, typed: t }; };
eq([mayHaveDraft(old("")), mayHaveDraft(old("fix it"))], [false, true], "in a box");
for (const t of ["", "❯ ", "$ ls\n❯ "]) eq(mayHaveDraft({ text: t, typed: t }), true, "no prompt to be seen: there may be one");
// a placeholder isn't a draft, what comes before a suggestion is
const cells = (s: string, cursor: number, hintFrom: number) => [...s].map((ch, i) => ({ ch, inverse: i === cursor, hint: i >= hintFrom }));
const drawn = (r: { text: string; typed: string }) => ({ text: `${rule}\n${r.text}\n${rule}`, typed: `${rule}\n${r.typed}\n${rule}` });
eq(mayHaveDraft(drawn(rowOf(cells('❯ Try "fix it"', 2, 3)))), false, "a placeholder under the cursor");
eq(mayHaveDraft(drawn(rowOf(cells("❯ fix the header", 6, 7)))), true, "text with a suggestion after it");
eq(mayHaveDraft(drawn(rowOf(cells("❯ hi ", 4, 99)))), true, "text before the cursor");
eq([0xa8a8a8, 0x666666, 0xffffff, 0x000000, 0x5769f7].map(isGrey), [true, true, false, false, false], "a hint's grey");
eq(justTyped("t"), false, "nobody typed");
noteTyping("t");
eq([justTyped("t"), justTyped("t", Date.now() + 1500)], [true, false], "a key that may not be drawn yet");

// Esc stops a turn (or a permission prompt) without a hook: the status the hooks left doesn't count then.
const at = 1_000_000, hook = { since: at }, still = { working: false, waiting: false, since: at };
const after = "  Interrupted · What should Claude do instead?\n─────\n❯\n─────\n  accept edits on";
eq(stopped(hook, still, after, at + 4000), true, "stopped a while ago");
eq(stopped(hook, still, after, at + 1000), false, "a prompt may be about to show");
eq(stopped(hook, { ...still, since: at + 3000 }, after, at + 4000), false, "the title went quiet just now");
eq(stopped(hook, { ...still, working: true }, after, at + 9000), false, "it works");
eq(stopped(hook, { ...still, waiting: true }, after, at + 9000), false, "nobody answered yet");
eq(stopped(hook, still, "❯ 1. Yes\n  2. No", at + 9000), false, "the question is on the screen");
eq(stopped(hook, still, `${after} · esc to interrupt`, at + 9000), false, "a turn goes on");
eq(stopped(hook, undefined, after, at + 9000), false, "nothing known of the tab");
eq(stopped(hook, still, after, at + 9000, at + 8000), false, "a key just answered a prompt or started a turn");
console.log("review link: ok");
