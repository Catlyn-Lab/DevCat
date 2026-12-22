// Closing a tab that shows a terminal of another computer: what ends the program there, what asks first
// and what leaves it running.
//   node --experimental-strip-types --test scripts/remote-closing.test.mjs
import assert from "node:assert/strict";
import test, { after, before, beforeEach } from "node:test";
import { closeHint, closePlan } from "../src/features/computers/closing.ts";

const term = (extra = {}) => ({ id: "t1", cwd: "/w", program: "claude", agent: true, origin: "computer:PC", startedAt: 1, cols: 80, rows: 24, mine: true, viewers: [], tabsHere: 1, ...extra });
const base = { name: "Mac", running: true, starting: false, online: true, readonly: false, working: false, own: true, there: term(), agent: "idle" };
const plan = (p) => closePlan({ ...base, ...p });

test("an idle terminal this computer started ends without a question", () => {
  assert.deepEqual(plan({}), { do: "end" });
  // attached again after a restart of DevCat here: the computer says it's ours
  assert.deepEqual(plan({ own: false }), { do: "end" });
  // closed before it opened
  assert.deepEqual(plan({ running: false, starting: true, there: null }), { do: "end" });
});

test("a working or waiting one asks", () => {
  assert.match(plan({ working: true }).why.join(), /working/);
  assert.match(plan({ agent: "working" }).why.join(), /working/);
  assert.match(plan({ agent: "waiting", working: true }).why.join(), /waits for your answer/);
});

test("a terminal somebody else started, or shows, asks", () => {
  assert.deepEqual(plan({ own: false, there: term({ mine: false, origin: "desktop" }) }), { do: "ask", why: ["It was started in Mac's window."] });
  assert.deepEqual(plan({ own: false, there: term({ mine: false, origin: "phone:Pixel" }) }), { do: "ask", why: ["It was started by Pixel."] });
  assert.deepEqual(plan({ there: term({ viewers: ["Pixel"] }) }), { do: "ask", why: ["Pixel shows it too."] });
  assert.deepEqual(plan({ there: term({ viewers: ["Pixel", "iPad"] }) }), { do: "ask", why: ["Pixel, iPad show it too."] });
  assert.deepEqual(plan({ there: term({ tabsHere: 2 }) }), { do: "ask", why: ["Another DevCat tab here shows it too."] });
});

test("an older DevCat there doesn't say whose it is: what this tab started ends, the rest asks", () => {
  const old = (origin) => { const { mine: _m, viewers: _v, ...t } = term({ origin }); return t; };
  assert.deepEqual(plan({ there: old("phone:PC") }), { do: "end" });
  assert.deepEqual(plan({ own: false, there: old("phone:PC") }), { do: "ask", why: ["It was started by PC, not by this tab."] });
  assert.deepEqual(plan({ own: false, there: old("desktop") }), { do: "ask", why: ["It was started in Mac's window."] });
});

test("no answer asks, offline can't end, ended and read-only just close", () => {
  assert.equal(plan({ there: null }).do, "ask");
  assert.equal(plan({ there: null, own: false }).do, "ask");
  assert.deepEqual(plan({ online: false, there: null }), { do: "offline" });
  assert.deepEqual(plan({ there: "gone" }), { do: "close" });
  assert.deepEqual(plan({ running: false, there: null }), { do: "close" });
  assert.deepEqual(plan({ readonly: true, there: null, working: true }), { do: "close" });
  assert.deepEqual(plan({ readonly: true, starting: true }), { do: "close" });
});

test("the strip above the terminal says what closing does", () => {
  assert.equal(closeHint({ name: "Mac", readonly: false, own: true }), "closing the tab ends it there");
  assert.equal(closeHint({ name: "Mac", readonly: false, own: false, origin: "desktop" }), "started in Mac's window: closing the tab asks before it ends there");
  assert.equal(closeHint({ name: "Mac", readonly: false, own: false }), "closing the tab asks before it ends there");
  assert.match(closeHint({ name: "Mac", readonly: true, own: true }), /leaves it running/);
});

// ---- the calls, with the real store, tab and backend code, a made-up computer and dialogs
let old = {}; // calls answered by an older DevCat there
let server, calls, asked, answer, there, refuse, opens = [];
let closeTab, backend, computers, conversation;
before(async () => {
  const { createServer } = await import("vite");
  globalThis.window = {
    addEventListener() {}, removeEventListener() {},
    __TAURI_INTERNALS__: {
      metadata: { currentWindow: { label: "win-1" }, currentWebview: { label: "win-1" } }, transformCallback: () => 0,
      invoke: async (cmd, a) => {
        if (cmd !== "computers_call") return undefined;
        calls.push(a.view ? [a.cmd, a.args?.id, a.view] : [a.cmd]);
        if (refuse === a.cmd) throw "the connection broke";
        if (a.cmd in old) { if (old[a.cmd]) return old[a.cmd]; throw `'${a.cmd}' isn't available from a paired device`; }
        return a.cmd === "agents" ? there : a.cmd === "pty_open" ? { id: opens.shift() ?? "t1" } : null;
      },
    },
  };
  globalThis.localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
  globalThis.sessionStorage = globalThis.localStorage;
  globalThis.location = new URL("http://localhost/");
  globalThis.history ??= { replaceState() {} };
  globalThis.ask = async (o) => (asked.push(o.title), answer);
  server = await createServer({
    configFile: false, logLevel: "error", server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true }, ssr: { noExternal: ["sonner"] },
    plugins: [{
      name: "no-dialogs", enforce: "pre",
      resolveId: (id) => (id.endsWith("connections/dialogs") ? "\0dialogs" : id === "sonner" ? "\0sonner" : null),
      load: (id) => (id === "\0dialogs" ? "export const confirmDialog = (o) => globalThis.ask(o); export const choiceDialog = confirmDialog;"
        : id === "\0sonner" ? "export const toast = { error: (m) => globalThis.toasts.push(m), success() {}, info() {} };" : null),
    }],
  });
  closeTab = await server.ssrLoadModule("/src/features/computers/closeTab.ts");
  backend = await server.ssrLoadModule("/src/features/terminal/ptyBackend.ts");
  computers = await server.ssrLoadModule("/src/features/computers/store.ts");
  conversation = await server.ssrLoadModule("/src/features/claude/conversation.ts");
});
after(() => server?.close());
beforeEach(() => {
  calls = []; asked = []; globalThis.toasts = []; answer = null; refuse = null; old = {};
  there = { terminals: [term()], agents: [] };
  computers.useComputers.setState({ computers: [{ id: "mac", name: "Mac", hostName: "Mac", access: "full", online: true }], conn: { mac: { state: "online" } } });
});
const tab = (extra = {}) => ({ id: "tab-1", title: "claude", computer: "mac", computerName: "Mac", pty: "t1", starting: false, own: true, working: false, ...extra });
/** The user closes the tab: the guard, then (if it may) the terminal pane goes. */
const close = async (t = tab()) => {
  const ok = await closeTab.mayClose(t);
  if (ok) await backend.remotePty("mac", "Mac", t.id).close(t.pty);
  return ok;
};
const ends = () => calls.filter(([c]) => c !== "agents");

test("closing the tab ends the program on the other computer", async () => {
  assert.equal(await close(), true);
  assert.deepEqual(ends(), [["pty_close", "t1", "win-1/tab-1"]]);
  assert.deepEqual(asked, []);
});

test("while it works: End, Keep running, or cancel", async () => {
  const working = tab({ working: true });
  answer = "confirm";
  await close(working);
  answer = "other";
  await close(working);
  answer = null;
  assert.equal(await close(working), false, "cancelled: the tab stays");
  assert.deepEqual(ends().map(([c]) => c), ["pty_close", "pty_detach"]);
  assert.deepEqual(asked, Array(3).fill("End it on Mac?"));
});

test("a tab that goes without the user closing it never ends the program", async () => {
  // Detach, Move to new window, a crash of the page: the pane goes, nobody asked to end it
  await backend.remotePty("mac", "Mac", "tab-1").close("t1");
  await backend.remotePty("mac", "Mac", "tab-2").detach("t1");
  assert.deepEqual(calls, [["pty_detach", "t1", "win-1/tab-1"], ["pty_detach", "t1", "win-1/tab-2"]]);
  // "End" counts once: the same tab id later starts from "leave it running" again
  calls = [];
  await close();
  await backend.remotePty("mac", "Mac", "tab-1").close("t1");
  assert.deepEqual(ends().map(([c]) => c), ["pty_close", "pty_detach"]);
});

const size = [80, 24];
test("a tab closed on a failed start doesn't end what the same tab shows later", async () => {
  // a session's tab has the same id each time it is opened
  const pane = () => backend.remotePty("mac", "Mac", "claude@mac/s1");
  const t = tab({ id: "claude@mac/s1", pty: null, starting: true });
  refuse = "pty_open";
  const opening = pane().open("/w", "claude", [], ...size);
  assert.equal(await closeTab.mayClose(t), true, "closed while it starts");
  await assert.rejects(opening);
  refuse = null;
  // opened again, then Detach: the program stays
  const again = pane();
  await again.close(await again.open("/w", "claude", [], ...size));
  assert.deepEqual(ends().map(([c]) => c), ["pty_open", "pty_open", "pty_detach"]);
  // the same for a tab that was closed before its start was even asked for, and then attaches
  calls = [];
  await closeTab.mayClose(t);
  await again.attach("t1");
  await again.detach("t1");
  assert.deepEqual(ends().map(([c]) => c), ["pty_attach", "pty_detach"]);
});

test("closed while it starts: that program ends, not the one the tab is opened with next", async () => {
  const t = tab({ pty: null, starting: true });
  const first = backend.remotePty("mac", "Mac", t.id), next = backend.remotePty("mac", "Mac", t.id);
  opens = ["a", "b"];
  const a = first.open("/w", "claude", [], ...size);
  await closeTab.mayClose(t);
  const b = next.open("/w", "claude", [], ...size);
  await first.close(await a);
  await next.close(await b);
  assert.deepEqual(ends().slice(2).map(([c, id]) => [c, id]), [["pty_close", "a"], ["pty_detach", "b"]]);
});

test("attached again after a lost connection, it still ends when the user closed it", async () => {
  const p = backend.remotePty("mac", "Mac", "tab-1");
  await p.attach("t1");
  await closeTab.mayClose(tab());
  await p.attach("t1");
  await p.detach("t1");
  assert.deepEqual(ends().map(([c]) => c), ["pty_attach", "pty_attach", "pty_close"]);
});

test("offline: nothing is ended, the user is told", async () => {
  computers.useComputers.setState({ conn: { mac: { state: "offline" } } });
  answer = true;
  assert.equal(await close(), true);
  assert.deepEqual([asked, calls.map(([c]) => c)], [["Mac isn't connected"], ["pty_detach"]]);
});

test("a read-only pairing only stops showing it", async () => {
  computers.useComputers.setState({ computers: [{ id: "mac", name: "Mac", access: "readonly", online: true }] });
  await close(tab({ working: true, own: false }));
  assert.deepEqual([asked, calls.map(([c]) => c)], [[], ["pty_detach"]]);
});

test("the computer doesn't answer: it asks instead of guessing", async () => {
  refuse = "agents";
  answer = "other";
  await close();
  assert.deepEqual([asked, ends().map(([c]) => c)], [["End it on Mac?"], ["pty_detach"]]);
});

test("ending it failed: the user hears of it", async () => {
  refuse = "pty_close";
  await close();
  assert.match(globalThis.toasts.join(), /Couldn't end "claude" on Mac: the connection broke/);
});

test("an older DevCat there: Claude Code's sessions, and what to do about the rest", async () => {
  old = { ai_sessions: null, ai_conversation: null, claude_sessions: [{ id: "s1", title: "Cart", messageCount: 2 }] };
  const l = await conversation.sessionsThere("mac", "Mac", "/w");
  assert.deepEqual(l.sessions.map((s) => [s.kind, s.id, s.resume]), [["claude", "s1", ["--resume", "s1"]]]);
  assert.match(l.old, /too old .* Update DevCat there/);
  await assert.rejects(conversation.loadConversation({ cwd: "/w", computer: "mac", computerName: "Mac" }, l.sessions[0]), (e) => /too old .* Update DevCat there/.test(e));
});

test("a conversation of another computer comes from there, and a refusal is said as it is", async () => {
  old = { ai_conversation: { markdown: "# Cart", messages: 1, hidden: false } };
  assert.equal((await conversation.loadConversation({ cwd: "/w", computer: "mac" }, { kind: "codex", id: "x1" })).markdown, "# Cart");
  refuse = "ai_conversation";
  await assert.rejects(conversation.loadConversation({ cwd: "/w", computer: "mac" }, { kind: "codex", id: "x1" }), (e) => /the connection broke/.test(e));
});
