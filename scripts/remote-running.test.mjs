// Checks for the running-terminals list and the agent choices of a remote computer:
//   node --experimental-strip-types --test scripts/remote-running.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { agentsMark, launchArgs, launchModeArgs, launchModes, notSupported, parentOf, runningSessions, shortPath, baseName, defaultProfile, pathText, profileName, profileProgram, programLabel, remoteTabKey, remoteTitle, sortRunning, startedBy, terminalProfiles } from "../src/features/computers/running.ts";

const kinds = {
  claude: { label: "Claude Code", program: "claude" },
  antigravity: { label: "Antigravity", program: "agy" },
  codex: { label: "OpenAI Codex", program: "codex" },
  custom: { label: "Custom", program: "" },
  agent: { label: "DevCat Agent", program: "" },
};
const prov = (id, kind, extra = {}) => ({ id, name: kinds[kind].label, kind, args: [], env: [], ...extra });

test("every terminal profile is offered, DevCat Agent is not", () => {
  const list = [prov("claude", "claude"), prov("a1", "agent"), prov("p2", "antigravity"), prov("p3", "codex"), prov("p4", "custom", { command: "/opt/x/bin/mine" })];
  assert.deepEqual(terminalProfiles(list).map((p) => p.id), ["claude", "p2", "p3", "p4"]);
  assert.deepEqual(terminalProfiles([prov("a1", "agent")]), []);
});

test("the first choice is the built-in Claude Code, else the first profile", () => {
  assert.equal(defaultProfile([prov("p2", "antigravity"), prov("claude", "claude")]), "claude");
  assert.equal(defaultProfile([prov("p2", "antigravity"), prov("p3", "codex")]), "p2");
  assert.equal(defaultProfile([]), "");
});

test("a profile is named by its own name, a Claude Code or Antigravity one with its account", () => {
  assert.equal(profileName(prov("p2", "antigravity")), "Antigravity");
  assert.equal(profileName(prov("p2b", "antigravity", { name: "Antigravity Work", login: "me@work.com" })), "Antigravity Work · me@work.com");
  assert.equal(profileName(prov("c2", "claude", { login: "me@example.com" })), "Claude Code · me@example.com");
  assert.equal(profileName(prov("p3", "codex", { name: "Codex (work)", login: "x" })), "Codex (work)");
});

test("the program of a profile: its command, else the kind's binary", () => {
  assert.equal(profileProgram(prov("p2", "antigravity"), kinds), "agy");
  assert.equal(profileProgram(prov("p4", "custom", { command: "/opt/x/bin/mine" }), kinds), "/opt/x/bin/mine");
  assert.equal(profileProgram(prov("p5", "custom"), kinds), undefined);
});

test("a running terminal's program gets the agent's label", () => {
  assert.equal(programLabel("agy", kinds), "Antigravity");
  assert.equal(programLabel("/Users/me/.local/bin/codex", kinds), "OpenAI Codex");
  assert.equal(programLabel("C:\\bin\\claude.exe", kinds), "Claude Code");
  assert.equal(programLabel("zsh", kinds), "zsh");
  assert.equal(programLabel("", kinds), "shell");
});

test("who started a terminal", () => {
  assert.equal(startedBy("desktop", "akbars-macbook-pro"), "akbars-macbook-pro's window");
  assert.equal(startedBy("phone:Pixel 9", "x"), "Pixel 9");
  assert.equal(startedBy("phone:", "x"), "a device");
  assert.equal(startedBy("computer:Akbar's PC", "x"), "Akbar's PC");
});

test("the list is newest first and does not change the input", () => {
  const a = [{ id: "1", startedAt: 5 }, { id: "2", startedAt: 9 }, { id: "3", startedAt: 7 }];
  assert.deepEqual(sortRunning(a).map((t) => t.id), ["2", "3", "1"]);
  assert.deepEqual(a.map((t) => t.id), ["1", "2", "3"]);
});

test("titles, keys and the path badge", () => {
  assert.equal(baseName("C:\\Users\\me\\app\\"), "app");
  assert.equal(baseName("/"), "/");
  assert.equal(remoteTitle("Antigravity", "/Users/me/app", "akbars-macbook-pro"), "Antigravity · app · akbars-macbook-pro");
  assert.equal(remoteTabKey("abc", "T1"), "term@abc/T1");
  assert.equal(pathText({ direct: true, rttMs: 35 }), "direct · 35 ms");
  assert.equal(pathText({ direct: false, rttMs: 140, relay: "https://aps1-1.relay.example.com/" }), "relay aps1-1 · 140 ms");
  assert.equal(pathText({ direct: false, rttMs: 90 }), "relay · 90 ms");
  assert.equal(pathText(null), "");
});

const running = (id, extra = {}) => ({ id, cwd: "/w", program: "claude", agent: true, origin: "desktop", startedAt: 1, cols: 80, rows: 24, ...extra });

test("a session that runs there is found, where Claude Code is now or where it started", () => {
  const a = {
    terminals: [running("t1", { session: "s1" }), running("t2", { session: "s2" }), running("t3"), running("t4", { session: "s4", startedAt: 5 }), running("t5", { session: "s4", startedAt: 2 })],
    // t2 moved on to another session (/clear); t3 was a new chat
    agents: [{ ptyId: "t2", sessionId: "s9", status: "working", since: 1 }, { ptyId: "t3", sessionId: "s3", status: "idle", since: 1 }, { ptyId: "gone", sessionId: "s7", status: "idle", since: 1 }],
  };
  const m = runningSessions(a);
  assert.deepEqual([...m].map(([s, t]) => [s, t.id]).sort(), [["s1", "t1"], ["s3", "t3"], ["s4", "t4"], ["s9", "t2"]]);
  assert.equal(runningSessions({}).size, 0);
});

test("a resumed session of any agent runs in its terminal, in the demo as on a real computer", async () => {
  const { demoComputers } = await import("../src/dev/demoComputers.ts");
  const call = (cmd, args) => demoComputers("computers_call", { id: "mac", cmd, args }, () => {});
  const { sessions } = await call("ai_sessions", { cwd: "/Users/ava/acme/storefront" });
  for (const [kind, providerId] of [["codex", "p-codex"], ["antigravity", "p-agy"]]) {
    const s = sessions.find((x) => x.kind === kind);
    const t = await call("pty_open", { cwd: "/Users/ava/acme/storefront", args: s.resume, providerId });
    const a = await call("agents", {});
    assert.ok(!a.agents.some((x) => x.ptyId === t.id), "only Claude Code reports its state");
    assert.equal(runningSessions(a).get(s.id)?.id, t.id, kind);
  }
});

test("the session list is read again when an agent there starts, ends or finishes a turn", () => {
  const a = { terminals: [running("t1")], agents: [{ ptyId: "t1", sessionId: "s1", status: "working", since: 1 }] };
  assert.equal(agentsMark(a), agentsMark(structuredClone(a)));
  assert.notEqual(agentsMark(a), agentsMark({ ...a, agents: [{ ...a.agents[0], status: "idle", since: 2 }] }));
  assert.notEqual(agentsMark(a), agentsMark({ ...a, terminals: [] }));
});

test("paths of the other computer, macOS or Windows", () => {
  assert.equal(shortPath("/Users/me/app", "/Users/me"), "~/app");
  assert.equal(shortPath("/Users/me", "/Users/me/"), "~");
  assert.equal(shortPath("/Users/menno/app", "/Users/me"), "/Users/menno/app");
  assert.equal(shortPath("C:\\Users\\me\\app", "C:\\Users\\me"), "~\\app");
  assert.equal(shortPath("/srv", null), "/srv");
  assert.equal(parentOf("/Users/me"), "/Users");
  assert.equal(parentOf("/Users"), "/");
  assert.equal(parentOf("/"), null);
  assert.equal(parentOf("C:\\Users"), "C:\\");
});

test("an older DevCat that doesn't know a call is told apart from other errors", () => {
  assert.ok(notSupported("'claude_sessions' isn't available from a paired device"));
  assert.ok(!notSupported("This device has read-only access."));
});

test("permission choices become the flags of the agent's CLI", () => {
  assert.deepEqual(launchModeArgs({ kind: "claude", args: [] }, "bypass"), ["--permission-mode", "bypassPermissions"]);
  assert.deepEqual(launchModeArgs({ kind: "claude", args: [] }, "plan"), ["--permission-mode", "plan"]);
  assert.deepEqual(launchModeArgs({ kind: "claude", args: [] }, ""), []);
  assert.deepEqual(launchModeArgs({ kind: "codex", args: [] }, "bypass"), ["--dangerously-bypass-approvals-and-sandbox"]);
  assert.deepEqual(launchModeArgs({ kind: "antigravity", args: [] }, "plan"), [], "a Claude Code choice adds nothing to another agent");
  assert.deepEqual(launchModeArgs({ kind: "antigravity", args: ["--dangerously-skip-permissions"] }, "bypass"), [], "not twice");
  assert.deepEqual(launchModeArgs({ kind: "codex", args: ["--yolo"] }, "bypass"), [], "the same flag by another name");
  assert.deepEqual(launchModes("custom"), []);
});

test("a resumed session's id stays the last argument", () => {
  assert.equal(launchArgs(launchModeArgs({ kind: "codex", args: [] }, "bypass"), ["resume", "r1"]).at(-1), "r1");
  assert.deepEqual(launchArgs([]), []);
});
