// Demo data for the past sessions of every coding agent (ai/history.rs) and for Computers: made-up
// computers that answer like their dispatcher does, one per case the sidebar and closing a tab have to
// handle. `__computerCalls` lists the calls made, for a look at what closing a tab asks for.
type Emit = (event: string, payload: unknown) => void;

const ago = (min: number) => new Date(Date.now() - min * 60_000).toISOString();

const session = (kind: string, id: string, title: string, min: number, messageCount: number, resume: string[], extra = {}) => ({ kind, id, title, firstPrompt: title, lastPrompt: title, updatedAt: ago(min), createdAt: ago(min + 40), messageCount, resume, ...extra });
const NOTES = [
  { kind: "cursor", why: "Cursor doesn't document how its CLI keeps chats, so DevCat can't list them.", failed: false },
  { kind: "custom", why: "DevCat doesn't know where a custom command keeps its history.", failed: false },
];

export const demoSessions = {
  sessions: [
    session("agent", "demo-chat", "Refunds in the last 30 days", 2, 2, []),
    session("claude", "c1", "Fix the failing checkout tests", 12, 38, ["--resume", "c1"], { gitBranch: "fix/checkout", costUsd: 1.42 }),
    session("codex", "x1", "Speed up the product search", 55, 14, ["resume", "x1"], { gitBranch: "main" }),
    session("antigravity", "a1", "Dark mode for the cart", 180, 23, ["--conversation", "a1"]),
    session("agent", "demo-2", "Add a cache to getOrder()", 190, 5, []),
    session("opencode", "ses_1", "Upgrade to React 19", 1500, 11, ["--session", "ses_1"]),
    session("aider", "2026-12-20-10-11-12", "Rename getOrder to findOrder", 3000, 4, []),
  ],
  notes: NOTES,
};

const LABELS: Record<string, string> = { claude: "Claude Code", codex: "OpenAI Codex", antigravity: "Antigravity", opencode: "opencode", aider: "Aider", agent: "DevCat Agent" };
export function demoConversation(args: Record<string, unknown>) {
  const all = [...demoSessions.sessions, ...remoteSessions];
  const s = all.find((x) => x.id === args.sessionId && x.kind === args.kind);
  if (!s) throw `${LABELS[String(args.kind)]} has no session ${args.sessionId} any more`;
  return {
    markdown: `# ${s.title}\n\n${LABELS[s.kind]} in \`${args.cwd}\`\n\n## User\n\n${s.title}. The staging key is token=[hidden]\n\n## ${LABELS[s.kind]}\n\nDone. I changed \`src/checkout/pay.ts\`:\n\n\`\`\`ts\nexport const total = (cart: Cart) => cart.items.reduce((n, i) => n + i.price * i.count, 0);\n\`\`\`\n\nAll 14 tests pass.\n`,
    messages: 2,
    hidden: true,
  };
}

const HOME = "/Users/ava";
const CWD = `${HOME}/acme/storefront`;
const remoteSessions = [
  session("claude", "r-idle", "Apple Pay in the payment sheet", 3, 24, ["--resume", "r-idle"], { gitBranch: "feat/apple-pay" }),
  session("codex", "r-codex", "Index the product search", 20, 12, ["resume", "r-codex"]),
  session("antigravity", "r-agy", "Empty state for the cart", 90, 18, ["--conversation", "r-agy"]),
  session("claude", "r-old", "Fix coupon rounding", 400, 61, ["--resume", "r-old"]),
  session("agent", "r-agent", "Weekly refunds report", 600, 6, []),
  session("aider", "r-aider", "Rename getOrder", 900, 4, []),
];

const computers = [
  { id: "mac", name: "Studio Mac", hostName: "Studio Mac", os: "macos", appVersion: "0.31.0", access: "full", lastSeen: Date.now(), online: true },
  { id: "old", name: "Old laptop", hostName: "Old laptop", os: "linux", appVersion: "0.24.0", access: "full", lastSeen: Date.now(), online: true },
  { id: "ro", name: "Build server", hostName: "Build server", os: "linux", appVersion: "0.31.0", access: "readonly", lastSeen: Date.now(), online: true },
  { id: "off", name: "Attic PC", hostName: "Attic PC", os: "windows", appVersion: "0.31.0", access: "full", lastSeen: Date.now() - 86_400_000, online: false },
];
const providers = [
  { id: "claude", name: "Claude Code", kind: "claude", args: [], env: [], builtin: true, login: "ava@acme.dev" },
  { id: "p-codex", name: "OpenAI Codex", kind: "codex", args: [], env: [] },
  { id: "p-agy", name: "Antigravity", kind: "antigravity", args: [], env: [] },
  { id: "p-cursor", name: "Cursor", kind: "cursor", args: [], env: [] },
  { id: "p-agent", name: "DevCat Agent", kind: "agent", args: [], env: [] },
];

interface Term { id: string; cwd: string; program: string; agent: boolean; origin: string; startedAt: number; cols: number; rows: number; session?: string; mine?: boolean; viewers?: string[]; status?: string }
const term = (id: string, program: string, origin: string, extra: Partial<Term> = {}): Term => ({ id, cwd: CWD, program, agent: program === "claude", origin, startedAt: Date.now() - 600_000, cols: 100, rows: 30, mine: false, viewers: [], ...extra });
const terminals: Record<string, Term[]> = {
  mac: [
    term("t-host", "claude", "desktop", { session: "r-idle", status: "idle" }),
    term("t-work", "claude", "computer:This PC", { mine: true, status: "working", session: "r-work" }),
    term("t-phone", "zsh", "phone:Pixel", { viewers: ["Pixel"] }),
  ],
  // an older DevCat says nothing about whose they are
  old: [term("t-o1", "claude", "desktop", { mine: undefined, viewers: undefined })],
  ro: [term("t-r1", "claude", "desktop", { status: "working" })],
  off: [],
};
/** The session a program's arguments name, as `claude/pty.rs` reads it (`session_arg`). */
function sessionArg(args: string[]): string | undefined {
  const flags = ["--resume", "--session-id", "--conversation", "--session", "resume"];
  for (const [i, a] of args.entries()) {
    const [flag, id] = a.split("=", 2);
    if (a.startsWith("--") && id && flags.includes(flag)) return id;
    if (flags.includes(a)) return args[i + 1]?.startsWith("-") ? undefined : args[i + 1];
  }
}
const views = new Map<string, Set<string>>();
let seq = 0;

const b64 = (s: string) => btoa(String.fromCharCode(...new TextEncoder().encode(s)));
const screen = (t: Term) => (t.program === "zsh" ? "\x1b[32mava@studio\x1b[0m ~/acme/storefront % " : `\x1b[1m${t.program}\x1b[0m in ${t.cwd}\r\n\r\n> ${t.session ? `resumed ${t.session}` : "ready"}\r\n`);

export const computerCalls: unknown[][] = [];
(globalThis as Record<string, unknown>).__computerCalls = computerCalls;

function call(id: string, cmd: string, a: Record<string, unknown>, view: string | null, emit: Emit): unknown {
  if (cmd !== "agents") computerCalls.push([id, cmd, a.id ?? a.cwd ?? null, a.args ?? null]);
  const c = computers.find((x) => x.id === id)!;
  if (!c.online) throw `${c.name} isn't connected`;
  const list = terminals[id];
  const old = id === "old";
  const shown = (pty: string) => views.get(`${id}/${pty}`) ?? views.set(`${id}/${pty}`, new Set()).get(`${id}/${pty}`)!;
  if (c.access === "readonly" && ["pty_open", "pty_close", "pty_write", "pty_resize", "ai_sessions", "ai_conversation"].includes(cmd)) throw "This device has read-only access. Change it on the computer: DevCat → Mobile → Paired devices.";
  switch (cmd) {
    case "agents": return {
      terminals: list.map(({ status: _s, ...t }) => ({ ...t, tabsHere: shown(t.id).size })),
      // (only Claude Code reports what it does)
      agents: list.filter((t) => t.status).map((t) => ({ ptyId: t.id, sessionId: t.session ?? null, status: t.status, since: 1 })),
      chats: [],
    };
    case "home_dir": return HOME;
    case "list_projects": return [{ id: "p1", name: "Shop", folders: [CWD, `${HOME}/acme/api-gateway`] }];
    case "claude_projects": return [{ cwd: CWD, sessionCount: 2, lastActive: ago(3) }, { cwd: `${HOME}/acme/api-gateway`, sessionCount: 6, lastActive: ago(700) }];
    case "claude_sessions": return remoteSessions.filter((s) => s.kind === "claude").map(({ kind: _k, resume: _r, ...s }) => s);
    case "ai_sessions": if (old) throw "'ai_sessions' isn't available from a paired device"; return { sessions: a.cwd === CWD ? remoteSessions : [], notes: NOTES };
    case "ai_conversation": if (old) throw "'ai_conversation' isn't available from a paired device"; return demoConversation(a);
    case "ai_providers_list": return providers;
    case "fs_list": return ["acme", "acme/storefront", "acme/api-gateway", "Documents"].filter((d) => `${HOME}/${d}`.startsWith(`${a.dir}/`) && !`${HOME}/${d}`.slice(String(a.dir).length + 1).includes("/"))
      .map((d) => ({ name: d.split("/").pop(), path: `${HOME}/${d}`, isDir: true, size: 0, ignored: false, isRepo: d.includes("/") }));
    case "pty_open": {
      const args = (a.args as string[] | undefined) ?? [];
      const program = a.providerId ? { claude: "claude", "p-codex": "codex", "p-agy": "agy", "p-cursor": "cursor-agent" }[String(a.providerId)] ?? "agent" : String(a.program ?? "zsh");
      const t = term(`t-new${++seq}`, program, "computer:This PC", { cwd: String(a.cwd), mine: old ? undefined : true, session: sessionArg(args), startedAt: Date.now(), status: program === "claude" ? "idle" : undefined });
      list.push(t);
      if (view) shown(t.id).add(view);
      setTimeout(() => emit("computer-event", { computer: id, event: "pty-output", payload: { id: t.id, data: b64(screen(t)), end: 10 } }), 50);
      const { status: _s, ...info } = t;
      return info;
    }
    case "pty_attach": {
      const t = list.find((x) => x.id === a.id);
      if (!t) throw "That terminal is closed";
      if (view) shown(t.id).add(view);
      return { info: t, data: b64(screen(t)), end: 10, agent: null };
    }
    case "pty_detach": if (view) shown(String(a.id)).delete(view); return null;
    case "pty_close": {
      const i = list.findIndex((x) => x.id === a.id);
      if (i >= 0) list.splice(i, 1);
      views.delete(`${id}/${a.id}`);
      emit("computer-event", { computer: id, event: "pty-exit", payload: { id: a.id, code: 0 } });
      return null;
    }
    case "pty_write": case "pty_resize": return null;
    default: throw `'${cmd}' isn't available from a paired device`;
  }
}

/** Undefined: not a command of this file. */
export function demoComputers(cmd: string, args: Record<string, unknown>, emit: Emit): unknown {
  switch (cmd) {
    case "ai_sessions": return demoSessions;
    case "claude_projects": return [{ cwd: CWD, sessionCount: 2, lastActive: ago(12) }, { cwd: `${HOME}/acme/api-gateway`, sessionCount: 6, lastActive: ago(700) }];
    case "ai_folders": return [{ cwd: `${HOME}/acme/search`, lastActive: ago(55) }, { cwd: CWD, lastActive: ago(2) }];
    case "ai_conversation": return demoConversation(args);
    case "computers_list": return computers;
    case "computers_find": return new Promise((r) => setTimeout(() => r([
      { name: "Ava's Mac mini", os: "macos", ip: "100.64.0.2", online: true, version: "0.45.0", paired: false, asks: true, problem: null },
      { name: "build-box", os: "linux", ip: "100.64.0.3", online: true, version: null, paired: false, asks: false, problem: "Update DevCat there, then look again" },
      { name: "old-laptop", os: "windows", ip: "100.64.0.4", online: false, version: null, paired: false, asks: false, problem: "It's offline" },
    ]), 600));
    case "computers_ask": emit("computer-pair", { stage: "waiting", hostName: "Ava's Mac mini", number: "482 107" }); return new Promise(() => {});
    case "computers_connect": {
      const c = computers.find((x) => x.id === args.id)!;
      if (!c.online) throw `Couldn't reach ${c.name}`;
      return null;
    }
    case "computers_rename": computers.forEach((c) => { if (c.id === args.id) c.name = String(args.name); }); return [...computers];
    case "computers_forget": computers.splice(computers.findIndex((c) => c.id === args.id), 1); return [...computers];
    case "computers_clipboard": return null;
    case "computers_call": return Promise.resolve().then(() => call(String(args.id), String(args.cmd), (args.args as Record<string, unknown> | null) ?? {}, args.view as string | null, emit));
    default: return undefined;
  }
}
