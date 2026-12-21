// Checks for the running-terminals list and the agent choices of a remote computer:
//   node --experimental-strip-types --test scripts/remote-running.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { baseName, defaultProfile, pathText, profileName, profileProgram, programLabel, remoteTabKey, remoteTitle, sortRunning, startedBy, terminalProfiles } from "../src/features/computers/running.ts";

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
