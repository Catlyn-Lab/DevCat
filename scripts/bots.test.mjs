// The bots' shared view logic (src/features/bots/logic.ts): node --experimental-strip-types --test scripts/bots.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { DAY, bar, changes, links, plainTool, statusText, withItem } from "../src/features/bots/logic.ts";

const now = 1_800_000_000_000;
const job = (bot, from, x = {}) => ({ id: bot + from, bot, kind: "task", from: { kind: "bot", id: from }, state: "done", createdAt: now - 1000, startedAt: now - 1000, finishedAt: now, ...x });

test("links count both ways, today, without answers", () => {
  const bots = [{ id: "a" }, { id: "b" }];
  const l = links([job("a", "b"), job("b", "a", { state: "working" }), job("a", "b", { kind: "reply" }), job("a", "b", { createdAt: now - DAY - 1 }), job("a", "gone"), job("a", "b", { from: { kind: "user", id: "b" } })], bots, now);
  assert.deepEqual(l, [{ a: "a", b: "b", n: 2, active: true }]);
});

test("a task's bar stays inside the last day", () => {
  assert.equal(bar(job("a", "b", { startedAt: null }), now), null);
  assert.equal(bar(job("a", "b", { startedAt: now - 3 * DAY, finishedAt: now - 2 * DAY }), now), null);
  assert.deepEqual(bar(job("a", "b", { startedAt: now - 2 * DAY, finishedAt: now - DAY / 2 }), now), { left: 0, width: 50 });
  assert.deepEqual(bar(job("a", "b", { startedAt: now - DAY / 4, finishedAt: null }), now), { left: 75, width: 25 });
});

test("a changed entry stays in its place", () => {
  const a = { id: "1", state: "open" }, b = { id: "2" };
  assert.deepEqual(withItem([a, b], { id: "1", state: "allowed" }), [{ id: "1", state: "allowed" }, b]);
  assert.deepEqual(withItem([a], b), [a, b]);
});

test("a change shows everything it takes away and adds, commands too", () => {
  const rule = (kind, text, patterns = []) => ({ id: "", kind, text, patterns });
  const before = { name: "Otto", role: "Reviews", instructions: "Be kind", rules: [rule("ask", "Push", ["Bash(git push:*)"]), rule("never", "Force push")] };
  const after = { ...before, instructions: "", rules: [rule("ask", "Push"), rule("never", "Force push")] };
  assert.deepEqual(changes(before, after).map((c) => c.sign + c.text), ["-Be kind", "-Push  (Bash(git push:*))", "+Push"]);
  assert.deepEqual(changes(before, before), []);
});

test("plain words", () => {
  assert.equal(plainTool("mcp__devcat__bot_screenshot http://localhost"), "Screenshot http://localhost");
  assert.equal(plainTool("bot_give Mira"), "Give work to Mira");
  assert.equal(plainTool("Bash npm test"), "Bash npm test");
  assert.equal(statusText({ status: "noTokens", tokensAt: null }), "no tokens until later");
  assert.equal(statusText({ status: "idle", last: null }), "new");
});
