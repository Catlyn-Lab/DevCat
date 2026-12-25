// Past sessions of every coding agent (ai/history.rs): what a row can do, and which session an open
// tab is on. No window APIs here (scripts/ai-history.test.mjs).
import type { AiFolder, AiKind, AiProvider, AiSession, AiSessions, ClaudeProject } from "../../lib/types";

/** What each agent is called (also in DevCat Mobile). */
export const KIND_LABEL: Record<AiKind, string> = {
  claude: "Claude Code",
  cursor: "Cursor",
  codex: "OpenAI Codex",
  gemini: "Gemini CLI",
  antigravity: "Antigravity",
  copilot: "GitHub Copilot",
  aider: "Aider",
  opencode: "opencode",
  commandcode: "Command Code",
  hermes: "Hermes Agent",
  custom: "Custom",
  agent: "DevCat Agent",
};

/** The kinds in the list, for the filter: the most recently used first. */
export function kindsOf(sessions: AiSession[]): AiKind[] {
  return [...new Set([...sessions].sort(newestFirst).map((s) => s.kind))];
}

export const newestFirst = (a: AiSession, b: AiSession) => (b.updatedAt ?? "").localeCompare(a.updatedAt ?? "");

export function filterSessions(sessions: AiSession[], kind: AiKind | null, query: string): AiSession[] {
  const q = query.trim().toLowerCase();
  return [...sessions].sort(newestFirst).filter((s) => (!kind || s.kind === kind) && (!q
    || [s.title, s.firstPrompt, s.lastPrompt, s.gitBranch].some((t) => t?.toLowerCase().includes(q)) || s.id.startsWith(q)));
}

/** Every folder with past sessions, newest first, each once (`key`: what makes two the same). Only
 *  Claude Code's folders come with a count, of its own sessions. */
export function pastFolders(claude: ClaudeProject[], others: AiFolder[], key: (cwd: string) => string): { cwd: string; claude: number; lastActive: string | null }[] {
  const by = new Map<string, { cwd: string; claude: number; lastActive: string | null }>();
  for (const f of [...claude.map((p) => ({ ...p, claude: p.sessionCount })), ...others.map((p) => ({ ...p, claude: 0 }))]) {
    const had = by.get(key(f.cwd));
    const lastActive = [had?.lastActive, f.lastActive].reduce<string | null>((a, b) => (b && (!a || Date.parse(b) > Date.parse(a)) ? b : a), null);
    by.set(key(f.cwd), { cwd: had?.cwd ?? f.cwd, claude: (had?.claude ?? 0) + f.claude, lastActive });
  }
  const at = (f: { lastActive: string | null }) => (f.lastActive ? Date.parse(f.lastActive) : 0);
  return [...by.values()].sort((a, b) => at(b) - at(a));
}

/** What to say about agents DevCat has no history of: a failed read always, "can't read it" only to
 *  someone who uses that agent. */
export function shownNotes(notes: AiSessions["notes"], providers: AiProvider[], kind: AiKind | null): AiSessions["notes"] {
  return notes.filter((n) => (!kind || n.kind === kind) && (n.failed || providers.some((p) => p.kind === n.kind)));
}

/** The connection a session goes on with: the one it belongs to, else the chosen one if it is of that
 *  kind, else the first of the kind (one with the main login, where that is a difference). */
export function connectionFor(s: Pick<AiSession, "kind" | "providerId">, providers: AiProvider[], selected?: string | null): AiProvider | null {
  if (s.providerId) return providers.find((p) => p.id === s.providerId) ?? null;
  // Claude Code's accounts share the transcripts; an Antigravity account has only its own
  const fits = providers.filter((p) => p.kind === s.kind && (s.kind !== "antigravity" || !p.ownLogin));
  return fits.find((p) => p.id === selected) ?? fits.find((p) => !p.ownLogin) ?? fits[0] ?? null;
}

/** The command that goes on with a session in a terminal; null when there is none, or when it would
 *  look in another login's history (an Antigravity account DevCat keeps apart). */
export function resumeCommand(s: AiSession, program: string): string | null {
  if (!s.resume.length || !program || s.providerId) return null;
  return [program, ...s.resume].join(" ");
}

/** The session an open tab's agent is on: agents other than Claude Code don't say, so it is the one of
 *  its kind that changed since the tab started it. `known`: the one it was started with. With several
 *  (two tabs of one agent in a folder) null, rather than a guess. */
export function sessionOfTab(sessions: AiSession[], t: { kind: AiKind; since: number; known?: string | null; providerId?: string | null; taken?: string[] }): AiSession | null {
  const mine = sessions.filter((s) => s.kind === t.kind && !t.taken?.includes(s.id) && (!s.providerId || s.providerId === t.providerId));
  const known = mine.find((s) => s.id === t.known) ?? null;
  // a moment of slack: the CLI's clock is the file's
  const changed = mine.filter((s) => s.updatedAt && Date.parse(s.updatedAt) >= t.since - 2000);
  if (known && (!changed.length || changed.includes(known))) return known;
  return changed.length === 1 ? changed[0] : null;
}
