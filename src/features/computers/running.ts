// The small, Tauri-free parts of the Running list and of the agents a computer offers (the dialogs
// and tabs use them; `node --experimental-strip-types --test scripts/remote-running.test.mjs` checks
// them). docs/remote-computers.md.
import type { AiProvider } from "../../lib/types";

/** One terminal on the other computer, as its `agents` call lists it (`claude::pty::PtyInfo`). */
export interface RunningTerminal {
  id: string;
  cwd: string;
  /** Program name ("claude", "zsh", "agy", …). */
  program: string;
  /** It runs Claude Code. */
  agent: boolean;
  /** "desktop" (the computer's own window) or "phone:<device name>" (a phone, or another computer). */
  origin: string;
  startedAt: number;
  cols: number;
  rows: number;
  /** The agent's session it was started on, if any. */
  session?: string;
  /** This computer started it. Hosts before 0.40 don't say (undefined), nor `viewers` and `session`. */
  mine?: boolean;
  /** The other devices that show it now. */
  viewers?: string[];
  /** How many tabs of this DevCat show it (added here: `computers.rs`). */
  tabsHere?: number;
}

/** What Claude Code reports about a terminal (`notify::hooks::AgentStatus`). */
export interface RunningAgent {
  ptyId: string;
  sessionId?: string | null;
  status: "working" | "idle" | "waiting";
  since: number;
  message?: string | null;
}

/** The answer of a computer's `agents` call (what Computers uses of it). */
export interface AgentsAnswer { terminals?: RunningTerminal[]; agents?: RunningAgent[] }

/** Past sessions that run in a terminal there right now: session id → that terminal. Opening one shows
 *  the terminal instead of starting a second agent on the session. */
export function runningSessions(a: AgentsAnswer): Map<string, RunningTerminal> {
  const status = new Map((a.agents ?? []).map((s) => [s.ptyId, s]));
  const out = new Map<string, RunningTerminal>();
  for (const t of sortRunning(a.terminals ?? []).reverse()) {
    // where Claude Code says it is, else the session it was started on
    const id = status.get(t.id)?.sessionId ?? t.session;
    if (id) out.set(id, t);
  }
  return out;
}

/** Changes when a session list may have changed: a terminal came or went, or an agent's turn did. */
export function agentsMark(a: AgentsAnswer): string {
  return [...(a.terminals ?? []).map((t) => t.id), ...(a.agents ?? []).map((s) => `${s.ptyId}:${s.sessionId}:${s.status}:${s.since}`)].sort().join(" ");
}

/** A path there, with the home folder as `~`. */
export function shortPath(p: string, home: string | null): string {
  if (!home) return p;
  const h = home.replace(/[\\/]+$/, "");
  return p === h ? "~" : p.startsWith(h) && /[\\/]/.test(p[h.length] ?? "") ? `~${p.slice(h.length)}` : p;
}

/** The folder above `p` (either kind of separator: the other computer may be Windows), null at the top. */
export function parentOf(p: string): string | null {
  const s = p.replace(/[\\/]+$/, "");
  const i = Math.max(s.lastIndexOf("/"), s.lastIndexOf("\\"));
  if (i < 0) return null;
  if (i === 0) return s.length > 1 ? "/" : null;
  const parent = s.slice(0, i);
  return /^[A-Za-z]:$/.test(parent) ? parent + s[i] : parent;
}

/** An older DevCat that doesn't know a call says so (`dispatch.rs`, the last arm). */
export const notSupported = (error: string): boolean => /isn't available from a paired device/.test(error);

/** The profiles that run in a terminal: every kind except the built-in DevCat Agent, which talks to a
 *  model API and has no CLI. */
export function terminalProfiles(list: AiProvider[]): AiProvider[] {
  return list.filter((p) => p.kind !== "agent");
}

/** The profile to select first: the built-in Claude Code one if there is one, else the first. */
export function defaultProfile(list: AiProvider[]): string {
  return list.find((p) => p.id === "claude")?.id ?? list[0]?.id ?? "";
}

/** What a profile is called in pickers and tab titles: its name, and for Claude Code / Antigravity the account. */
export function profileName(p: AiProvider): string {
  return (p.kind === "claude" || p.kind === "antigravity") && p.login ? `${p.name} · ${p.login}` : p.name;
}

/** The program a profile runs, for a tab's own title check: its command, else the kind's binary. */
export function profileProgram(p: AiProvider, kinds: Record<string, { program: string }>): string | undefined {
  return (p.command?.trim() || kinds[p.kind]?.program || "") || undefined;
}

/** A permission choice for a new or resumed chat there: the flags the agent's CLI takes. */
export interface LaunchMode { value: string; label: string; args: string[] }

const BYPASS_FLAG: Record<string, string[]> = {
  claude: ["--permission-mode", "bypassPermissions"],
  codex: ["--dangerously-bypass-approvals-and-sandbox"],
  antigravity: ["--dangerously-skip-permissions"],
  gemini: ["--yolo"],
  cursor: ["--force"],
};

/** The choices for one agent kind, none when DevCat knows no flag for it. "" adds nothing, so that
 *  computer's own setting applies. */
export function launchModes(kind: string): LaunchMode[] {
  const bypass = BYPASS_FLAG[kind];
  if (!bypass) return [];
  const claude = kind === "claude"
    ? [["acceptEdits", "Auto-accept edits"], ["plan", "Plan"], ["auto", "Auto"]].map(([value, label]) => ({ value, label, args: ["--permission-mode", value] }))
    : [];
  return [{ value: "", label: "Default", args: [] }, ...claude, { value: "bypass", label: "Bypass permissions", args: bypass }];
}

/** The flags to add for `choice`: none when that agent has no such choice, or its connection's own
 *  arguments have the flag already (some CLIs refuse a flag given twice). */
export function launchModeArgs(p: Pick<AiProvider, "kind" | "args">, choice: string): string[] {
  const args = launchModes(p.kind).find((m) => m.value === choice)?.args ?? [];
  // Codex: --yolo is the same flag by another name
  const names = p.kind === "codex" ? [args[0], "--yolo"] : [args[0]];
  return args.length === 1 && p.args.some((a) => names.includes(a)) ? [] : args;
}

/** The arguments of a chat started there. The permission flags come first: a resumed session's id has
 *  to stay the last one (an ended tab is copied by it, `conversation.ts`). */
export const launchArgs = (modeArgs: string[], resume: string[] = []): string[] => [...modeArgs, ...resume];

/** The last part of a path, either kind of separator (the other computer may be Windows). */
export function baseName(p: string): string {
  return p.split(/[\\/]/).filter(Boolean).pop() ?? p;
}

/** A program's name without its folder and `.exe`. */
export function programBase(program: string): string {
  return program.split(/[\\/]/).pop()?.replace(/\.exe$/i, "") ?? program;
}

/** What to call a running terminal's program: the agent's label when it is one of the known agents
 *  (`kinds`: kind → { label, program }), else the program name. */
export function programLabel(program: string, kinds: Record<string, { label: string; program: string }>): string {
  const base = programBase(program);
  for (const k of Object.values(kinds)) if (k.program && k.program.toLowerCase() === base.toLowerCase()) return k.label;
  return base || "shell";
}

/** Who started a terminal: "its window" on the computer, or the device that opened it. */
export function startedBy(origin: string, computerName: string): string {
  if (origin === "desktop") return `${computerName}'s window`;
  // "computer:": another computer's DevCat (Computers); older hosts said "phone:" for those too
  const m = /^(phone|computer):/.exec(origin);
  if (m) return origin.slice(m[0].length) || "a device";
  return origin || "unknown";
}

/** The running terminals, newest first. */
export function sortRunning(list: RunningTerminal[]): RunningTerminal[] {
  return [...list].sort((a, b) => b.startedAt - a.startedAt);
}

/** The tab title of a terminal shown from another computer: `claude · app · akbars-macbook-pro`. */
export function remoteTitle(label: string, cwd: string, computerName: string): string {
  return `${label} · ${baseName(cwd)} · ${computerName}`;
}

/** The connection path of a computer, for the badge on its tabs: "direct · 35 ms". */
export function pathText(p: { direct: boolean; rttMs: number; relay?: string | null } | null | undefined): string {
  if (!p) return "";
  const relay = (p.relay ?? "").replace(/^https?:\/\//, "").split(".")[0];
  return `${p.direct ? "direct" : relay ? `relay ${relay}` : "relay"} · ${p.rttMs} ms`;
}

/** The tab key of a terminal on another computer (docs/remote-computers.md). */
export const remoteTabKey = (computer: string, pty: string): string => `term@${computer}/${pty}`;
