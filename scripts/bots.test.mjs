// The bots' shared view logic (src/features/bots/logic.ts): node --experimental-strip-types --test scripts/bots.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { cardLine, nothingNew, plainText, remindText, topicOrder, waitingIn, withoutQuiet, DAY, bar, canHandOver, changes, chatTitle, helpers, links, newest, newestOf, onTheWay, pairedAs, plainTool, remembered, request, rooms, statusText, talk, unreachable, waitsAt, waitsText, withItem, membersFor, pickable, toNames } from "../src/features/bots/logic.ts";

const now = 1_800_000_000_000;
const job = (bot, from, x = {}) => ({ id: bot + from, bot, kind: "task", from: { kind: "bot", id: from }, state: "done", createdAt: now - 1000, startedAt: now - 1000, finishedAt: now, ...x });

test("links count both ways, today, without answers", () => {
  const bots = [{ id: "a" }, { id: "b" }];
  const l = links([job("a", "b"), job("b", "a", { state: "working" }), job("a", "b", { kind: "reply" }), job("a", "b", { createdAt: now - DAY - 1 }), job("a", "gone"), job("a", "b", { from: { kind: "user", id: "b" } })], bots, now);
  assert.deepEqual(l, [{ a: "a", b: "b", n: 2, active: true }]);
});

test("the bots of a computer that doesn't answer stay on the list, with why", () => {
  const s = remembered({ computer: "c1", name: "Mini", heardAt: now, waiting: 0, bots: [{ id: "x", name: "Ada", role: "Reviews", project: "Shop", status: "working", admin: false }, { name: "from an old one" }] });
  assert.deepEqual(s.bots.map((b) => [b.id, b.name, b.project, b.status, b.job]), [["x", "Ada", "Shop", "idle", null]]);
  assert.deepEqual(rooms({ "": { bots: [], topics: [] }, c1: s }, () => "Mini"), []);
  assert.equal(unreachable("Mini", true, undefined), "");
  assert.match(unreachable("Mini", false, "x"), /isn't connected/);
  assert.match(unreachable("Mini", true, "The bots there don't answer"), /connected, but: The bots/);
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
const topic = (id, name, bots, x = {}) => ({ id, projectId: "p", project: "Shop", name, made: true, was: [], bots, createdAt: 1, at: 10, jobs: [], needs: 0, ...x });

test("the same topic on two computers is one, and a bot is in it once", () => {
  const here = { bots: [{ id: "a", admin: true, project: "Shop" }, { id: "b" }], topics: [topic("t1", "Checkout", [member("b", "Bob"), member("a", "Admin"), member("", "Rex", "office")], { jobs: ["1"], needs: 1 }), topic("t2", "Exports", [member("b", "Bob")], { at: 99 })] };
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

test("a topic has the Admin, and the automatic ones of before stay apart", () => {
  const s = { bots: [{ id: "a", admin: true, project: "shop" }, { id: "b" }], topics: [topic("t1", "Checkout", [member("b", "Bob")], { about: "Paying" }), { ...topic("t2", "checkout", [member("b", "Bob")]), made: undefined }] };
  const all = rooms({ "": s, c1: { bots: [{ id: "x", admin: true, project: "Shop" }, { id: "r" }], topics: [topic("t3", "Checkout", [member("r", "Rex")])] } }, () => "Mini");
  assert.deepEqual(all.map((r) => [r.made, r.about, r.members.map((m) => m.name + m.computer).join()]), [[true, "Paying", "Admin,Bob,Rexc1"], [false, "", "Bob"]]);
});

test("which bots a topic can have, and what each computer is told", () => {
  const bot = (id, name, x = {}) => ({ id, name, project: "Shop", admin: false, ...x });
  const states = {
    "": { bots: [bot("a", "Admin", { admin: true }), bot("b", "Bob"), bot("z", "Zoe", { project: "Blog" })], others: [{ computer: "c1", name: "mini", bots: [bot("r", "Rex")] }, { computer: "c9", name: "old", bots: [bot("", "Ada")] }] },
    c1: { bots: [bot("x", "Admin", { admin: true }), bot("r", "Rex", { project: "shop" })], others: [{ computer: "h", name: "laptop", bots: [bot("b", "Bob")] }] },
  };
  const all = pickable(states, "Shop", () => "Mini");
  assert.deepEqual(all.map((m) => [m.name, m.computer, m.id, m.where]), [["Bob", "", "b", ""], ["Rex", "c1", "r", "Mini"], ["Ada", "c9", "", "old"]]);
  // (the other one's name as this computer calls it: work finds it by that)
  assert.deepEqual(membersFor("", all, states[""].others), [member("b", "Bob"), member("", "Rex", "mini"), member("", "Ada", "old")]);
  assert.deepEqual(membersFor("c1", all, states.c1.others), [member("", "Bob", "laptop"), member("r", "Rex"), member("", "Ada", "old")]);
});

test("one message to several bots shows once, with who got it", () => {
  const to = { msg: "m", to: ["b", "c"] };
  const items = [said("a", "1", 1, "text", "Who knows?", to), said("b", "2", 1, "text", "Who knows?", to), said("c", "3", 1, "text", "Who knows?", to), said("b", "4", 2, "text", "I do")];
  const all = talk([{ computer: "", items, more: false }]);
  assert.deepEqual(all.map((x) => x.item.id), ["1", "4"]);
  assert.deepEqual(all[0].got.map((g) => g.bot), ["a", "b", "c"]);
  assert.deepEqual([toNames(all[0].item), toNames(all[1].item), toNames({ kind: "task", data: { to: "Bob" } })], ["b, c", "", ""]);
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

test("a chat that is read again keeps what was loaded and what didn't change", () => {
  const i = (id, state = "") => ({ id: String(id), state });
  const old = { items: [i(1), i(2), i(3, "open")], more: true };
  const now = newestOf(old, { items: [i(2), i(3, "allowed"), i(4)], more: true });
  assert.deepEqual(now, { items: [i(1), i(2), i(3, "allowed"), i(4)], more: true });
  assert.equal(now.items[1], old.items[1]);
  assert.deepEqual(newestOf({ items: [i(1)], more: false }, { items: [], more: false }).items, []);
});

test("a message on its way shows until the chat has it", () => {
  const said = (id, text, kind = "user") => ({ id, text, from: { kind } });
  const s = { id: "x", text: "go", after: "2" };
  assert.deepEqual(onTheWay([said("1", "go"), said("2", "ok", "bot")], [s]), [s]);
  assert.deepEqual(onTheWay([said("1", "go"), said("2", "ok", "bot"), said("3", "go")], [s]), []);
  assert.deepEqual(onTheWay([], [{ ...s, after: null }]).length, 1);
});

test("a bot that waits for an answer says so", () => {
  const card = { id: "c", state: "open", job: "j", data: { live: true } };
  assert.equal(waitsAt({ job: "j", status: "asks" }, [{ ...card, id: "b", state: "allowed" }, card]), card);
  assert.equal(waitsAt({ job: null, status: "asks" }, [card]), undefined);
  assert.equal(waitsAt({ job: "j", status: "asks" }, [{ ...card, data: {} }]), undefined);
  assert.equal(waitsText({ name: "Ada", queued: 0 }), "Ada waits for your answer");
  assert.equal(waitsText({ name: "Ada", queued: 1 }), "Ada waits for your answer. Your next message starts after it");
  assert.equal(waitsText({ name: "Ada", queued: 3 }), "Ada waits for your answer. 3 things start after it");
});

test("a request is in words, with the command behind it", () => {
  assert.deepEqual(request({ text: "May I do this? Look", data: { tool: "Bash", detail: "gh pr list", purpose: "Look at the pull requests" } }), { title: "Look at the pull requests", code: "gh pr list", plain: true });
  assert.deepEqual(request({ text: "x", data: { tool: "Bash", detail: "gh pr list" } }), { title: "May I run this command?", code: "gh pr list", plain: false });
  assert.deepEqual(request({ text: "Send the report", data: { run: "send.sh" } }), { title: "Send the report", code: "send.sh", plain: true });
  assert.equal(request({ text: "x", data: { tool: "mcp__a__b", detail: "{}" } }).title, "May I do this?");
});

test("a bot's computer is found among the paired ones", () => {
  const m = [{ id: "a", name: "Laptop" }, { id: "b", name: "Server" }, { id: "c", name: "Twin" }, { id: "d", name: "twin" }];
  assert.equal(pairedAs(m, "server", "a"), "b");
  assert.equal(pairedAs(m, "Laptop", "a"), undefined);
  assert.equal(pairedAs(m, "Twin", "a"), undefined);
  assert.equal(pairedAs(m, "Other"), undefined);
});

test("a run with nothing to tell isn't in the chat, what the user asked is", () => {
  const i = (id, kind, text, job, from = { kind: "bot" }) => ({ id, at: 1, from, kind, text, job, state: "", data: null });
  const plan = { kind: "schedule" };
  const list = [
    i("1", "task", "Look", "a", plan), i("2", "text", "Tidak ada yang baru.", "a"),
    i("3", "task", "Look", "b", plan), i("4", "text", "#12 waits for you", "b"),
    i("5", "text", "Anything new?", "c", { kind: "user" }), i("6", "text", "Nothing new.", "c"),
    i("7", "task", "Look", "d", plan), i("8", "text", "No changes", ""),
  ];
  assert.deepEqual(withoutQuiet(list, "d").map((x) => x.id), ["3", "4", "5", "6", "7"]);
  const fine = list.slice(2, 6);
  assert.equal(withoutQuiet(fine, null), fine, "the same list: nothing is drawn again");
  assert.ok(nothingNew("NOTHING_NEW") && nothingNew("**Tidak ada yang baru.**") && !nothingNew("Nothing new in #12, #13 is merged") && !nothingNew(""));
  assert.deepEqual(talk([{ computer: "", more: false, items: list.slice(0, 2).map((item) => ({ bot: "x", item })) }]).map((x) => x.item.id), ["1"]);
});

test("what waits, in a line, and where", () => {
  const card = (kind, text, data = {}) => ({ id: kind, kind, text, data, state: "open" });
  assert.deepEqual(cardLine(card("approval", "May I do this? x", { purpose: "Merge **#7**", detail: "gh pr merge 7", tool: "Bash" })), { what: "Approval", text: "Merge #7" });
  assert.deepEqual(cardLine(card("approval", "May I run this?", { run: "make x" })), { what: "Approval", text: "make x" });
  assert.deepEqual(cardLine(card("change", "c", { bot: "Ada", what: "Merges by itself" })), { what: "Rule change", text: "Ada: Merges by itself" });
  assert.equal(plainText("**Rex merged [#9](https://x.y/9)**\n\n> `ok`"), "Rex merged #9 ok");
  const all = [{ bot: "a", topic: "t", item: {} }, { bot: "a", topic: null, item: {} }, { bot: "b", topic: "t", item: {} }];
  assert.deepEqual([waitingIn(all, { bot: "a" }).length, waitingIn(all, { topic: "t" }).length], [2, 2]);
});

test("topics that go on come first and are never folded away", () => {
  const r = (id, x = {}) => ({ key: id, name: id, made: true, parts: [{ computer: "", id }], jobs: [], needs: 0, ...x });
  const o = topicOrder([r("quiet"), r("works", { made: false, jobs: ["/j"] }), r("asks", { made: false }), r("over", { made: false })], [{ bot: "a", topic: "asks", item: {} }]);
  assert.deepEqual([o.running, o.quiet, o.over].map((l) => l.map((x) => x.key)), [["works", "asks"], ["quiet"], ["over"]]);
});

test("reminders in words", () => {
  const r = (minutes, from, to, days = []) => remindText({ on: true, minutes, hours: { from, to, days } });
  assert.equal(r(5, "08:00", "22:00"), "Every 5 minutes, 08:00 to 22:00");
  assert.equal(r(60, "", "", [1, 2]), "Every hour, day and night, Mon Tue");
  assert.equal(remindText({ on: false, minutes: 5, hours: { from: "", to: "", days: [] } }), "Off");
});
