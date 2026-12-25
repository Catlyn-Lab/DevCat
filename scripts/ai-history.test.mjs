// The Sessions list of every coding agent: filter, which connection goes on with a session, the resume
// command, and which session an open tab is on.
//   node --experimental-strip-types --test scripts/ai-history.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { connectionFor, filterSessions, kindsOf, pastFolders, resumeCommand, sessionOfTab, shownNotes } from "../src/features/claude/history.ts";

const T = Date.parse("2026-12-20T10:00:00Z");
const at = (min) => new Date(T + min * 60_000).toISOString();
const s = (kind, id, min, extra = {}) => ({ kind, id, title: `${kind} ${id}`, messageCount: 2, updatedAt: at(min), resume: ["--resume", id], ...extra });
const list = [s("claude", "c1", 1), s("codex", "x1", 5, { resume: ["resume", "x1"] }), s("antigravity", "a1", 3, { gitBranch: "feat/cart" }), s("codex", "x2", 0), s("aider", "d1", 2, { resume: [] })];

test("every agent's sessions, newest first, by agent and by text", () => {
  assert.deepEqual(filterSessions(list, null, "").map((x) => x.id), ["x1", "a1", "d1", "c1", "x2"]);
  assert.deepEqual(filterSessions(list, "codex", "").map((x) => x.id), ["x1", "x2"]);
  assert.deepEqual(filterSessions(list, null, "CART").map((x) => x.id), ["a1"]);
  assert.deepEqual(filterSessions(list, "codex", "cart"), []);
  assert.deepEqual(kindsOf(list), ["codex", "antigravity", "aider", "claude"]);
});

test("folders with past sessions of any agent, each once, newest first", () => {
  const key = (c) => c.replace(/\\/g, "/").toLowerCase();
  const claude = [{ cwd: "D:\\repos", sessionCount: 2, lastActive: at(1) }, { cwd: "/w/old", sessionCount: 1, lastActive: null }];
  // Claude Code's times have an offset, the others end in Z
  const others = [{ cwd: "d:/repos", lastActive: at(9) }, { cwd: "/w/agy", lastActive: "2026-12-20T12:05:00+02:00" }];
  assert.deepEqual(pastFolders(claude, others, key), [
    { cwd: "D:\\repos", claude: 2, lastActive: at(9) },
    { cwd: "/w/agy", claude: 0, lastActive: "2026-12-20T12:05:00+02:00" },
    { cwd: "/w/old", claude: 1, lastActive: null },
  ]);
  assert.deepEqual(pastFolders([], [], key), []);
});

test("the resume command is the CLI's own; none where it can't resume or needs another login", () => {
  assert.equal(resumeCommand(list[1], "codex"), "codex resume x1");
  assert.equal(resumeCommand(list[4], "aider"), null);
  assert.equal(resumeCommand(s("antigravity", "a2", 0, { providerId: "acc" }), "agy"), null);
});

test("a session goes on with a connection of its own agent", () => {
  const p = (id, kind, extra = {}) => ({ id, kind, name: id, args: [], env: [], ...extra });
  const all = [p("claude", "claude"), p("claude-2", "claude", { ownLogin: true }), p("codex", "codex"), p("agy-acc", "antigravity", { ownLogin: true }), p("agy", "antigravity")];
  const pick = (x, sel) => connectionFor(x, all, sel)?.id ?? null;
  assert.equal(pick({ kind: "claude" }, "claude-2"), "claude-2", "the accounts share their transcripts");
  assert.equal(pick({ kind: "claude" }, "codex"), "claude");
  assert.equal(pick({ kind: "codex" }, "claude"), "codex");
  assert.equal(pick({ kind: "antigravity" }, "agy-acc"), "agy", "not in another account's history");
  assert.equal(pick({ kind: "antigravity", providerId: "agy-acc" }), "agy-acc");
  assert.equal(pick({ kind: "antigravity", providerId: "deleted" }), null);
  assert.equal(pick({ kind: "opencode" }), null);
});

test("the session a tab is on", () => {
  const tab = (extra) => sessionOfTab(list, { kind: "codex", since: T + 4 * 60_000, ...extra })?.id ?? null;
  assert.equal(tab({}), "x1", "the one that changed since it started");
  assert.equal(tab({ since: T - 1 }), null, "two changed: no guess");
  assert.equal(tab({ since: T - 1, taken: ["x1"] }), "x2", "the other tab has x1");
  assert.equal(tab({ since: T + 9 * 60_000 }), null, "nothing said yet");
  assert.equal(tab({ since: T + 9 * 60_000, known: "x2" }), "x2", "resumed, nothing said yet");
  assert.equal(tab({ since: T - 1, known: "x2" }), "x2");
  assert.equal(tab({ known: "x2" }), "x1", "it moved on to another session");
});

test("agents without a readable history are named to those who use them", () => {
  const notes = [{ kind: "cursor", why: "a", failed: false }, { kind: "opencode", why: "b", failed: true }];
  assert.deepEqual(shownNotes(notes, [], null).map((n) => n.kind), ["opencode"]);
  assert.deepEqual(shownNotes(notes, [{ kind: "cursor" }], null).map((n) => n.kind), ["cursor", "opencode"]);
  assert.deepEqual(shownNotes(notes, [{ kind: "cursor" }], "codex"), []);
});
