// `vite --mode demo`: a DevCat Agent that answers a message with a made-up turn, event by event as
// the backend sends them (`agent-event`), so the chat can be looked at while it works. What the
// message says picks the turn: see `script`.
import type { AgentBlock, AgentLiveEvent } from "../lib/types";

type Emit = (event: string, payload: unknown) => void;
type Step = AgentLiveEvent | { wait: number };

const usage = { input_tokens: 12_400, output_tokens: 310, cache_read_tokens: 9_800 };
const running = new Map<string, { stopped: boolean }>();
const seqs = new Map<string, number>();
let calls = 0;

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
  const read = call("read", { path: "src/cart/total.ts" });
  const tests = call("shell", { command: "pnpm test cart" });
  return [
    ...step("I'll look at the cart first.", read), start(read), { wait: 300 }, result(read, "     1\texport const total = 0;"),
    ...step("", tests), ...shell(tests, ["> storefront@1.4.0 test", "> vitest run cart", "", ...Array.from({ length: 28 }, (_, i) => ` ✓ cart/total.test.ts > case ${i + 1}`), " Tests  28 passed (28)"], 120),
    ...step("All 28 cart tests pass."),
  ];
}

export function demoSend(sessionId: string, text: string, emit: Emit) {
  const run = { stopped: false };
  running.set(sessionId, run);
  const began = Date.now();
  let open: { id: string; said: string } | null = null;
  void (async () => {
    send(emit, sessionId, { type: "turnStart", text });
    for (const s of script(text)) {
      if ("wait" in s) await new Promise((r) => setTimeout(r, s.wait));
      if (run.stopped) break;
      if ("wait" in s) continue;
      if (s.type === "toolCall") open = { id: s.id, said: "" };
      if (s.type === "toolProgress" && open) open.said += s.chunk;
      if (s.type === "toolResult") open = null;
      send(emit, sessionId, s);
    }
    if (run.stopped && open) send(emit, sessionId, { type: "toolResult", id: open.id, content: `${open.said}Stopped by the user.`, is_error: true });
    running.delete(sessionId);
    send(emit, sessionId, { type: "turnEnd", end: run.stopped ? "stopped" : "answered", error: null, usage, title: "Demo chat", elapsedMs: Date.now() - began });
  })();
  return null;
}

export function demoStop(sessionId: string) {
  const r = running.get(sessionId);
  if (r) r.stopped = true;
  return null;
}
