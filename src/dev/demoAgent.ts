// `vite --mode demo`: a DevCat Agent that answers a message with a made-up turn, event by event as
// the backend sends them (`agent-event`), so the chat can be looked at while it works. What the
// message says picks the turn: see `script`.
import type { AgentBlock, AgentLiveEvent, AgentShell } from "../lib/types";

type Emit = (event: string, payload: unknown) => void;
type Step = AgentLiveEvent | { wait: number } | { background: string };

const usage = { input_tokens: 12_400, output_tokens: 310, cache_read_tokens: 9_800 };
const running = new Map<string, { stopped: boolean; queued: string[] }>();
const seqs = new Map<string, number>();
let calls = 0;
const asked = new Map<string, (ok: boolean) => void>();

const send = (emit: Emit, sessionId: string, event: AgentLiveEvent) => {
  const seq = (seqs.get(sessionId) ?? 0) + 1;
  seqs.set(sessionId, seq);
  emit("agent-event", { sessionId, event, seq });
};

/** One step of the model: what it says, then its calls. */
function step(text: string, ...tools: { id: string; name: string; input: Record<string, unknown> }[]): Step[] {
  const content: AgentBlock[] = [...(text ? [{ type: "text" as const, text }] : []), ...tools.map((t) => ({ type: "tool_use" as const, ...t }))];
  return [
    ...(text ? [{ type: "text" as const, text }] : []),
    ...tools.map((t) => ({ type: "toolStart" as const, id: t.id, name: t.name })),
    { wait: 200 },
    { type: "step", content, usage },
  ];
}
const call = (name: string, input: Record<string, unknown>) => ({ id: `d${++calls}`, name, input });
type Call = ReturnType<typeof call>;
const start = (c: Call): Step => ({ type: "toolCall", ...c, summary: "" });
const result = (c: Call, content: string, is_error = false): Step => ({ type: "toolResult", id: c.id, content, is_error });

/** A command that prints `lines`, one every `every` ms. */
function shell(c: Call, lines: string[], every: number, code = 0): Step[] {
  return [start(c), ...lines.flatMap((l): Step[] => [{ type: "toolProgress", id: c.id, chunk: `${l}\n` }, { wait: every }]), result(c, lines.join("\n") + (code ? `\n(exit code ${code})` : ""), !!code)];
}

function script(text: string): Step[] {
  // "count to 5", "count to 60"
  const n = Number(/count to (\d+)/.exec(text)?.[1] ?? 0);
  if (n) {
    const c = call("shell", { command: `for i in $(seq 1 ${n}); do echo $i; sleep 1; done` });
    return [...step("", c), ...shell(c, Array.from({ length: n }, (_, i) => String(i + 1)), 1000), ...step(`It counted to ${n}.`)];
  }
  // "300 steps": a long turn, for how a long chat scrolls
  const many = Number(/(\d+) steps/.exec(text)?.[1] ?? 0);
  if (many) {
    return Array.from({ length: many }, (_, i) => {
      const c = i % 3 ? call("read", { path: `src/file${i}.ts` }) : call("edit", { path: `src/file${i}.ts`, old_string: numbered(40, "old"), new_string: numbered(44, i % 2 ? "new" : "old") });
      return [{ type: "step", content: [{ type: "tool_use", ...c }], usage }, start(c), result(c, i % 3 ? numbered(80, "     1\tline") : "Edited (1 replacement).")] as Step[];
    }).flat().concat([{ wait: 1000 * Number(/for (\d+)s/.exec(text)?.[1] ?? 0) }], step("Done."));
  }
  // "dev server": started in the background, asked about, read, and left running
  if (/dev server/.test(text)) {
    const dev = call("shell", { command: "pnpm dev --port 5199", background: true });
    const get = call("shell", { command: "curl -s localhost:5199 | head -3" });
    const out = call("shell_output", { id: "job_1" });
    return [
      ...step("I'll start the dev server.", dev), { type: "approval", request: { toolUseId: dev.id, tool: "shell", kind: "exec", summary: "pnpm dev --port 5199", input: { command: "pnpm dev --port 5199", background: true } } }, { wait: 1500 },
      start(dev), { wait: 400 }, { background: "pnpm dev --port 5199" }, result(dev, "Started in the background as job_1. Read what it prints with `shell_output`, stop it with `shell_stop`. So far:\n  VITE v8.1.0  ready in 412 ms\n  ➜  Local: http://localhost:5199/"),
      ...step("", get), ...shell(get, ["<!doctype html>", "<html lang=\"en\">", "  <head>"], 100),
      ...step("", out), start(out), { wait: 200 }, result(out, "job_1 is running, for 3 s so far (output up to byte 118).\n[GET] / 200"),
      ...(/twice/.test(text) ? [{ background: "pnpm test --watch" }] : []),
      { wait: /slowly/.test(text) ? 6000 : 0 }, ...step("The dev server runs at http://localhost:5199 and answers."),
    ];
  }
  if (/total/.test(text)) return fixTotal();
  const read = call("read", { path: "src/cart/total.ts" });
  const tests = call("shell", { command: "pnpm test cart" });
  return [
    ...step("I'll look at the cart first.", read), start(read), { wait: 300 }, result(read, "     1\texport const total = 0;"),
    ...step("", tests), ...shell(tests, ["> storefront@1.4.0 test", "> vitest run cart", "", ...Array.from({ length: 28 }, (_, i) => ` ✓ cart/total.test.ts > case ${i + 1}`), " Tests  28 passed (28)"], 120),
    ...step("All 28 cart tests pass."),
  ];
}

const numbered = (n: number, word: string) => Array.from({ length: n }, (_, i) => `${word} ${i + 1}`).join("\n");
const source = (n: number) => Array.from({ length: n }, (_, i) => `${String(i + 1).padStart(6)}\tline ${i + 1}`).join("\n");

/** "fix the cart total": three reads, a search, an edit, a new file, a test that fails and one that passes. */
function fixTotal(): Step[] {
  const reads = [["src/cart/total.ts", 42], ["src/cart/tax.ts", 118], ["src/cart/total.test.ts", 260]].map(([path, n]) => ({ c: call("read", { path }), n: n as number }));
  const find = call("grep", { pattern: "cartTotal\\(" });
  const edit = call("edit", { path: "src/cart/total.ts",
    old_string: "export function cartTotal(lines: Line[]) {\n  let sum = 0;\n  for (const l of lines) sum += l.price * l.qty;\n  return sum;\n}",
    new_string: "export function cartTotal(lines: Line[]) {\n  // cents, so 0.1 + 0.2 is 0.3\n  let cents = 0;\n  for (const l of lines) cents += Math.round(l.price * 100) * l.qty;\n  return cents / 100;\n}" });
  const write = call("write", { path: "src/cart/rounding.test.ts", content: Array.from({ length: 30 }, (_, i) => `test("case ${i + 1}", () => expect(cartTotal(lines[${i}])).toBe(${i}.3));`).join("\n") });
  const bad = call("shell", { command: "pnpm test rounding" });
  const good = call("shell", { command: "pnpm test cart" });
  return [
    ...step("I'll read the cart code first.", ...reads.map((r) => r.c)), ...reads.flatMap((r) => [start(r.c), { wait: 150 }, result(r.c, source(r.n))]),
    ...step("", find), start(find), { wait: 200 }, result(find, "src/cart/total.ts:12: export function cartTotal(\nsrc/checkout/pay.ts:40:   const due = cartTotal(lines);"),
    ...step("", edit), start(edit), { wait: 400 }, result(edit, "Edited src/cart/total.ts (1 replacement)."),
    ...step("", write), start(write), { wait: 400 }, result(write, "Created src/cart/rounding.test.ts (30 lines)."),
    ...step("", bad), ...shell(bad, ["> vitest run rounding", "Error: No test files found"], 300, 1),
    ...step("", good), ...shell(good, ["> vitest run cart", " Tests  58 passed (58)"], 700),
    ...step("The total is now added up in cents, so it no longer shows 0.30000000000000004."),
  ];
}

export function demoSend(sessionId: string, text: string, mentions: string[], emit: Emit) {
  // while it works: the message waits for the end of the step
  const now = running.get(sessionId);
  if (now) {
    now.queued.push(text);
    send(emit, sessionId, { type: "queued", text });
    return null;
  }
  const run = { stopped: false, queued: [] as string[] };
  running.set(sessionId, run);
  const began = Date.now();
  let open: { id: string; said: string } | null = null;
  void (async () => {
    send(emit, sessionId, { type: "turnStart", text });
    for (const m of mentions.filter((m) => m.startsWith(".env"))) send(emit, sessionId, { type: "hook", event: "Permissions", message: `@${m} wasn't given to the agent: your rule \`Read(.env*)\` keeps it from the agent.` });
    const got = mentions.filter((m) => !m.startsWith(".env"));
    for (const s of mentions.length ? step(!got.length ? "I can't see that file." : `I got ${got.map((m) => `\`${m}\``).join(", ")} with your message.`) : script(text)) {
      if ("wait" in s) await new Promise((r) => setTimeout(r, s.wait));
      if (run.stopped) break;
      if ("wait" in s) continue;
      if ("background" in s) { demoShell(sessionId, s.background, emit); continue; }
      if (s.type === "toolCall") open = { id: s.id, said: "" };
      if (s.type === "toolProgress" && open) open.said += s.chunk;
      send(emit, sessionId, s);
      if (s.type !== "toolResult") continue;
      open = null;
      for (const text of run.queued.splice(0)) send(emit, sessionId, { type: "userMessage", text });
    }
    if (run.stopped && open) send(emit, sessionId, { type: "toolResult", id: open.id, content: `${open.said}Stopped by the user.`, is_error: true });
    running.delete(sessionId);
    send(emit, sessionId, { type: "turnEnd", end: run.stopped ? "stopped" : "answered", error: null, usage, title: "Demo chat", elapsedMs: Date.now() - began });
  })();
  return null;
}

// Background commands: each prints a line a second.
const shells = new Map<string, AgentShell[]>();
const told = (emit: Emit, sessionId: string) => send(emit, sessionId, { type: "shells", shells: [...(shells.get(sessionId) ?? [])] });
function demoShell(sessionId: string, command: string, emit: Emit) {
  const list = shells.get(sessionId) ?? [];
  shells.set(sessionId, [...list, { id: `job_${Number(list[list.length - 1]?.id.slice(4) ?? 0) + 1}`, command, startedMs: Date.now(), endedMs: null, state: "running", code: null }]);
  told(emit, sessionId);
}
const demoShells = (sessionId: string) => shells.get(sessionId) ?? [];
export const demoCloseShells = (sessionId: string) => { shells.delete(sessionId); return null; };
export function demoShellOutput(sessionId: string, id: string, since: number) {
  const s = demoShells(sessionId).find((x) => x.id === id);
  if (!s) throw "That command isn't kept anymore.";
  const n = Math.floor(((s.endedMs ?? Date.now()) - s.startedMs) / 1000);
  const all = ["  VITE v8.1.0  ready in 412 ms", "  ➜  Local: http://localhost:5199/", ...Array.from({ length: n }, (_, i) => `[GET] /page-${i + 1} 200`)].join("\n") + "\n";
  return { text: all.slice(since), next: all.length, cut: false };
}
/** `id` null: all of them (Stop, with the agent's). */
export async function demoShellStop(sessionId: string, id: string | null, emit: Emit) {
  await new Promise((r) => setTimeout(r, 300));
  const list = demoShells(sessionId);
  const over = id && list.find((s) => s.id === id)?.state !== "running";
  shells.set(sessionId, over ? list.filter((s) => s.id !== id) : list.map((s) => (s.state === "running" && (!id || s.id === id) ? { ...s, state: "stopped", endedMs: Date.now() } : s)));
  told(emit, sessionId);
  return null;
}

export function demoStop(sessionId: string) {
  const r = running.get(sessionId);
  if (r) r.stopped = true;
  for (const no of asked.values()) no(false);
  asked.clear();
  return null;
}

/** `!command`, as the backend runs one: "push" is asked about (an ask rule), "secret" refused. */
export function demoRunCommand(sessionId: string, command: string, emit: Emit) {
  if (running.has(sessionId)) throw "The agent is working: run the command when it's done, or stop it first.";
  const run = { stopped: false, queued: [] as string[] };
  running.set(sessionId, run);
  const c = { ...call("shell", { command }), id: `user-${++calls}` };
  const lines = /git status/.test(command) ? ["On branch main", "Changes not staged for commit:", "\tmodified:   src/cart/total.ts"]
    : /sleep/.test(command) ? Array.from({ length: 20 }, (_, i) => `tick ${i + 1}`) : ["ok"];
  void (async () => {
    send(emit, sessionId, { type: "userCommand", id: c.id, command });
    let refused = /secret/.test(command) ? "Not run: the user's permission rule `Bash(cat secret*)` refuses it." : "";
    if (/push/.test(command)) {
      send(emit, sessionId, { type: "approval", request: { toolUseId: c.id, tool: "shell", kind: "exec", summary: command, input: { command }, rule: "the rule `Bash(git push:*)` says so" } });
      if (!(await new Promise<boolean>((r) => asked.set(c.id, r)))) refused = "The user declined this call.";
    }
    if (refused) send(emit, sessionId, result(c, refused, true) as AgentLiveEvent);
    else {
      let said = "";
      for (const s of shell(c, lines, 200, /fail/.test(command) ? 1 : 0)) {
        if ("background" in s) continue;
        if ("wait" in s) { await new Promise((r) => setTimeout(r, s.wait)); continue; }
        if (run.stopped) { send(emit, sessionId, result(c, `${said}Stopped by the user.`, true) as AgentLiveEvent); break; }
        if (s.type === "toolProgress") said += s.chunk;
        send(emit, sessionId, s);
      }
    }
    running.delete(sessionId);
    send(emit, sessionId, { type: "userCommandEnd", error: null });
  })();
  return null;
}
export function demoApprove(toolUseId: string, decision: { decision: string }) {
  asked.get(toolUseId)?.(decision.decision !== "deny");
  asked.delete(toolUseId);
  return null;
}
