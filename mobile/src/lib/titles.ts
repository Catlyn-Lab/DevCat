// What each running agent works on: the title of its session (Claude Code's own title, or the name
// given with /rename), so a list of terminals in the same folder can be told apart.
import { useEffect } from "react";
import { create } from "zustand";
import { agentKind } from "./agentkind";
import { host, useApp } from "./store";
import type { AgentStatus, AiSessions, PtyInfo, SessionMeta } from "./types";

/** Lists read from the computer, per computer, kind and folder. */
interface Known { at: number; list: { id: string; title: string; updatedAt?: string | null }[] }
const known = new Map<string, Known>();
const useTitles = create<{ titles: Record<string, string> }>(() => ({ titles: {} }));

/** How long a folder's list is good for; a session it doesn't have yet is looked for sooner. */
const FRESH = 60_000;
const RETRY = 10_000;
/** The kinds whose sessions have titles (`claude_sessions`, `ai_sessions`). */
const TITLED = new Set(["claude", "codex", "antigravity", "gemini"]);
const kindOf = (t: PtyInfo) => {
  const kind = agentKind(t);
  return kind && TITLED.has(kind) ? kind : undefined;
};

const sessionOf = (t: PtyInfo, a: AgentStatus | undefined) => a?.sessionId || t.session || null;
/** Claude files a session under the folder it was started in; it may work in another one since. */
const foldersOf = (t: PtyInfo, a: AgentStatus | undefined) => [...new Set([t.cwd, a?.cwd ?? ""])].filter((c) => c && !/^[a-z]+:\/\//i.test(c));

async function read(machine: string, kind: string, cwd: string, needs: boolean) {
  const key = `${machine}/${kind}/${cwd}`;
  const have = known.get(key);
  if (have && Date.now() - have.at < (needs ? RETRY : FRESH)) return;
  known.set(key, { at: Date.now(), list: have?.list ?? [] });
  try {
    const list = kind === "claude"
      ? await host<SessionMeta[]>("claude_sessions", { cwd })
      : (await host<AiSessions>("ai_sessions", { cwd })).sessions.filter((s) => s.kind === kind);
    known.set(key, { at: Date.now(), list: list.map((s) => ({ id: s.id, title: s.title, updatedAt: s.updatedAt })) });
  } catch { /* offline, read-only or an older computer: the folder's name stays */ }
}

const real = (title?: string) => (title && title !== "Untitled session" ? title : undefined);

function titleOf(machine: string, t: PtyInfo, agents: Record<string, AgentStatus>, terms: PtyInfo[]): string | undefined {
  const kind = kindOf(t);
  if (!kind) return undefined;
  const lists = foldersOf(t, agents[t.id]).map((c) => known.get(`${machine}/${kind}/${c}`)?.list ?? []);
  const id = sessionOf(t, agents[t.id]);
  if (id) return real(lists.flat().find((s) => s.id === id)?.title);
  // Most other agents don't say which session they're on: the folder's newest one written since the
  // terminal started, when no other terminal there could have written it.
  if (kind === "claude" || terms.some((x) => x.id !== t.id && x.cwd === t.cwd && kindOf(x) === kind)) return undefined;
  const since = lists.flat().filter((s) => s.updatedAt && Date.parse(s.updatedAt) >= t.startedAt);
  return real(since.sort((a, b) => Date.parse(b.updatedAt!) - Date.parse(a.updatedAt!))[0]?.title);
}

let running = false;
async function refresh() {
  const { current, terms, agents, conn } = useApp.getState();
  if (!current || running || conn[current]?.state !== "online") return;
  running = true;
  try {
    for (const t of terms) {
      const kind = kindOf(t);
      if (!kind) continue;
      const needs = !titleOf(current, t, agents, terms);
      for (const cwd of foldersOf(t, agents[t.id])) {
        if (useApp.getState().current !== current) return;
        await read(current, kind, cwd, needs);
      }
    }
    const now = useApp.getState();
    if (now.current !== current) return;
    useTitles.setState({ titles: Object.fromEntries(now.terms.flatMap((t) => { const x = titleOf(current, t, now.agents, now.terms); return x ? [[t.id, x]] : []; })) });
  } finally {
    running = false;
  }
}

/** The session titles of the running agents, by terminal id. */
export function useTermTitles(): Record<string, string> {
  // again when a terminal opens, an agent moves to another session, or its turn starts or ends
  const what = useApp((s) => `${s.current} ${s.conn[s.current ?? ""]?.state} ${s.terms.map((t) => `${t.id}:${s.agents[t.id]?.sessionId ?? ""}:${s.agents[t.id]?.status ?? ""}`).join(",")}`);
  useEffect(() => {
    void refresh();
    const t = setInterval(() => { if (!document.hidden) void refresh(); }, 15_000);
    return () => clearInterval(t);
  }, [what]);
  return useTitles((s) => s.titles);
}
