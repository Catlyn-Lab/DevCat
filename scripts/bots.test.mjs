// The bots' shared view logic (src/features/bots/logic.ts): node --experimental-strip-types --test scripts/bots.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { DAY, bar, canHandOver, changes, chatTitle, helpers, links, newest, plainTool, rooms, statusText, talk, withItem } from "../src/features/bots/logic.ts";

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

// ---------------------------------------------------------------- topics

const member = (id, name, computer = "") => ({ id, name, computer });
const topic = (id, name, bots, x = {}) => ({ id, projectId: "p", project: "Shop", name, was: [], bots, createdAt: 1, at: 10, jobs: [], needs: 0, ...x });

test("the same topic on two computers is one, and a bot is in it once", () => {
  const here = { bots: [{ id: "a", admin: true }, { id: "b" }], topics: [topic("t1", "Checkout", [member("b", "Bob"), member("a", "Admin"), member("", "Rex", "office")], { jobs: ["1"], needs: 1 }), topic("t2", "Exports", [member("b", "Bob")], { at: 99 })] };
  const there = { bots: [{ id: "r" }], topics: [topic("t9", "Payments", [member("r", "Rex"), member("", "Bob", "home")], { was: ["checkout "], jobs: ["1"], at: 50 })] };
  const all = rooms({ c1: there, "": here }, () => "office");
  assert.deepEqual(all.map((r) => [r.name, r.parts.length, r.at, r.needs]), [["Exports", 1, 99, 0], ["Checkout", 2, 50, 1]]);
  assert.deepEqual(all[1].members.map((m) => [m.name, m.computer, m.id, m.where]), [["Admin", "", "a", ""], ["Bob", "", "b", ""], ["Rex", "c1", "r", "office"]]);
  assert.deepEqual(all[1].jobs, ["/1", "c1/1"]);
  // another project's topic of that name stays its own, and a DevCat without topics has none
  assert.equal(rooms({ "": here, c1: { bots: [], topics: [topic("t9", "Checkout", [], { project: "Blog" })] }, c2: { bots: [] } }, () => "x").length, 3);
});

const said = (bot, id, at, kind, text, data = null) => ({ bot, item: { id, at, kind, text, data, from: { kind: "bot", id: bot, name: bot }, state: "", job: "j" } });

test("a group chat shows a task and its answer once, in order", () => {
  const items = [said("a", "1", 1, "task", "Fix it", { to: "Bob" }), said("b", "2", 2, "task", "Fix it"), said("b", "3", 3, "text", "Fixed"), said("a", "4", 4, "text", "Fixed", { about: "Fix it" }), said("a", "5", 5, "text", "All done")];
  assert.deepEqual(talk([{ computer: "", items, more: false }]).map((x) => x.item.id), ["2", "3", "5"]);
  // the other bot's own chat isn't here: the copies are what there is
  assert.deepEqual(talk([{ computer: "", items: [items[0], items[3]], more: false }]).map((x) => x.item.id), ["1", "4"]);
  // what one computer hasn't loaded yet isn't shown as if nothing was said
  assert.deepEqual(talk([{ computer: "", items, more: false }, { computer: "c", items: [said("r", "9", 4, "text", "Hi")], more: true }]).map((x) => x.item.id), ["9", "5"]);
});

test("a page read again keeps what was loaded before it", () => {
  const p = (...ids) => ids.map((n) => said("a", String(n), n, "text", "x"));
  assert.deepEqual(newest({ items: p(1, 2, 3), more: true }, { items: p(3, 4), more: true }), { items: p(1, 2, 3, 4), more: true });
  assert.deepEqual(newest({ items: p(1, 2), more: false }, { items: p(8, 9), more: true }), { items: p(8, 9), more: true });
  assert.deepEqual(newest(undefined, { items: [], more: false }), { items: [], more: false });
});

// ---------------------------------------------------------------- agents a bot starts

test("each agent's steps are put together where it was started", () => {
  const s = (at, kind, text, agent) => ({ at, kind, text, ...(agent ? { agent } : {}) });
  const log = [s(1, "start", "Claude Code"), s(2, "agent", "Read a", "x"), s(3, "tool", "Read b.rs"), s(4, "agent", "Read c", "y"), s(5, "tool", "Read a.rs", "x"), s(6, "text", "It's fine", "x"), s(7, "agentEnd", "done", "x"), s(8, "tool", "Read c.rs", "y")];
  const shape = (l) => l.map((x) => (x.kind === "helper" ? `${x.name}:${x.state}:${x.end}:${x.steps.length}` : x.text));
  assert.deepEqual(shape(helpers(log, true)), ["Claude Code", "Read a:done:7:2", "Read b.rs", "Read c:working:null:1"]);
  // the task ended, or was started anew: nothing of it still works
  assert.deepEqual(shape(helpers(log, false))[3], "Read c:stopped:8:1");
  assert.deepEqual(shape(helpers([...log, s(9, "start", "Codex")], true))[3], "Read c:stopped:8:1");
  // it was asked again
  assert.deepEqual(shape(helpers([...log, s(9, "agent", "Read a", "x")], true))[1], "Read a:working:null:2");
  // a log from before agents were told apart
  const old = [s(1, "tool", "Task Read a"), s(2, "output", "x")];
  assert.deepEqual(helpers(old, true), old);
  assert.equal(helpers([s(1, "tool", "Read a.rs", "z")], true)[0].name, "Agent");
});

test("handing a chat over", () => {
  assert.equal(chatTitle("# Speed up the search\n\nCodex in `x`"), "Speed up the search");
  assert.equal(chatTitle("# Conversation\n"), "");
  assert.equal(chatTitle("text\n# Not this"), "");
  assert.deepEqual(["0.45.0", "0.46.0", "1.0.0", "demo", undefined].map(canHandOver), [false, true, true, true, true]);
});
