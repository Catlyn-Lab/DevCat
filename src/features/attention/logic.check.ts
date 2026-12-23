// node --experimental-strip-types src/features/attention/logic.check.ts
import type { Tab } from "../../tabs/types.ts";
import { answersPrompt, chatState, nextAttention, reopenSpec, stepTab, tabAt, tabKey, tabStatus, type TabStatus } from "./logic.ts";

let failed = 0;
const eq = (got: unknown, want: unknown, what: string) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) { failed++; console.error(`FAIL ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`); }
};

eq([tabStatus(undefined), tabStatus({ working: true, waiting: true }), tabStatus({ working: true, done: true }), tabStatus({ done: true })], [null, "waiting", "working", "finished"], "status order");

const s: Record<string, TabStatus> = { a: "finished", b: null, c: "waiting", d: "working", e: "waiting" };
const st = (id: string) => s[id];
const ids = ["a", "b", "c", "d", "e"];
eq([nextAttention(ids, "b", st), nextAttention(ids, "c", st), nextAttention(ids, "e", st), nextAttention(ids, null, st)], ["c", "e", "c", "c"], "waiting first, after the active tab, wrapping");
eq([nextAttention(["a", "b", "d"], "b", st), nextAttention(["b", "d"], "b", st), nextAttention(["c"], "c", st)], ["a", null, null], "else finished, else nothing");

eq([stepTab(ids, "e", 1), stepTab(ids, "a", -1), stepTab(ids, null, 1), stepTab([], "a", 1)], ["a", "e", "a", null], "next / previous wrap");
eq([tabAt(ids, 2), tabAt(ids, 9), tabAt(ids, 7)], ["b", "e", null], "⌘1-9");

const key = (k: string, code: string, m: { c?: boolean; m?: boolean; a?: boolean; s?: boolean }) => ({ key: k, code, ctrlKey: !!m.c, metaKey: !!m.m, altKey: !!m.a, shiftKey: !!m.s });
const cw = key("w", "KeyW", { c: true });
eq(tabKey(cw, false, false), { do: "close" }, "Ctrl+W");
eq([tabKey(cw, false, true), tabKey(cw, true, false), tabKey(key("w", "KeyW", { m: true }), true, true)], [null, null, { do: "close" }], "Ctrl+W stays in a terminal and, on macOS, with the program; ⌘W closes, in a terminal too");
eq([tabKey(key("T", "KeyT", { m: true, s: true }), true, true), tabKey(key("T", "KeyT", { c: true, s: true }), false, true)], [{ do: "reopen" }, { do: "reopen" }], "reopen");
eq(tabKey(key("J", "KeyJ", { c: true, s: true }), false, true), { do: "jump" }, "jump");
eq(tabKey(key("T", "KeyT", { m: true, s: true, a: true }), true, false), null, "⌥⇧⌘T is the AI workspace's terminal");
eq([tabKey(key("Tab", "Tab", { c: true }), true, true), tabKey(key("Tab", "Tab", { c: true, s: true }), false, true), tabKey(key("}", "BracketRight", { m: true, s: true }), true, false)], [{ do: "step", by: 1 }, { do: "step", by: -1 }, { do: "step", by: 1 }], "next / previous");
eq([tabKey(key("3", "Digit3", { m: true }), true, true), tabKey(key("3", "Digit3", { c: true }), false, false), tabKey(key("3", "Digit3", { c: true }), false, true), tabKey(key("3", "Digit3", {}), false, false)], [{ do: "at", n: 3 }, { do: "at", n: 3 }, null, null], "digits");

eq(["\r", "\x1b", "\x03", "2", "a", "\x1b[A", "\x1b[I", " "].map(answersPrompt), [true, true, true, true, false, false, false, false], "what answers a terminal's prompt");

const item = (status: string) => ({ kind: "tool", status });
eq(chatState({ busy: true, items: [item("done"), item("running")] }), { working: true, waiting: false }, "a chat at work");
for (const status of ["approval", "question", "plan"]) eq(chatState({ busy: true, items: [item(status)] }), { working: false, waiting: true }, `a ${status} card`);
eq(chatState({ busy: false, items: [item("approval")] }), { working: false, waiting: false }, "a chat that isn't running");

const tab = (o: object) => ({ id: "t-1", title: "T", ...o }) as Tab;
const query = reopenSpec(tab({ type: "query", connId: "c", initialSql: "old", dirty: true, autoRun: "full" }), null, "select 1") as unknown as Record<string, unknown>;
eq([query.initialSql, query.dirty, "autoRun" in query], ["select 1", true, false], "an unsaved query keeps its text and is never run again");
eq([reopenSpec(tab({ type: "welcome" }), null), reopenSpec(tab({ type: "terminal", cwd: "/p", program: "docker" }), null), reopenSpec(tab({ type: "terminal", cwd: "/p", computer: "m" }), null), reopenSpec(tab({ type: "terminal", cwd: "/p", attach: "x" }), null)], [null, null, null, null], "nothing that runs a program or is someone else's");
eq(!!reopenSpec(tab({ type: "terminal", cwd: "/p" }), null), true, "a shell");
eq([reopenSpec(tab({ type: "claude", cwd: "/p" }), null), reopenSpec(tab({ type: "claude", cwd: "/p", ghost: true }), "s")], [null, null], "no session, or a ghost chat");
eq((reopenSpec(tab({ type: "claude", cwd: "/p", sessionId: "old" }), "new") as { sessionId?: string }).sessionId, "new", "the session it was on");
eq([reopenSpec(tab({ type: "network", profileId: "" }), null), reopenSpec(tab({ type: "file", path: "/a", dirty: true }), null)?.dirty], [null, false], "discarded edits don't come back");

if (failed) throw new Error(`${failed} failed`);
console.log("attention: ok");
