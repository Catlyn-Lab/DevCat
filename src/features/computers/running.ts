// The small, Tauri-free parts of "Running terminals" and of the agents a computer offers (the dialogs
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
}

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
