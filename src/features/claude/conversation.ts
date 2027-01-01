// "Copy conversation": a session's text as Markdown on this computer's clipboard, from the Sessions list
// and from an open tab, of this computer or of another one (Computers).
import { toast } from "sonner";
import { api } from "../../lib/api";
import type { AiConversation, AiKind, AiSession, AiSessions, SessionMeta } from "../../lib/types";
import { useTabs } from "../../store/tabs";
import type { Tab } from "../../tabs/types";
import { useAgent } from "../agent/store";
import { useBots } from "../bots/store";
import { callError, computersApi } from "../computers/api";
import { notSupported, programBase, runningSessions, type AgentsAnswer } from "../computers/running";
import { useComputers } from "../computers/store";
import { remoteTabPty } from "../terminal/ptyBackend";
import { resumeCommand, sessionOfTab } from "./history";
import { CLAUDE_PROVIDER_ID, findProvider, KINDS, useProviders } from "./providers";
import { detectSession, useClaude } from "./store";

type Place = { cwd: string; computer?: string; computerName?: string };

const tooOld = (computer: string, name: string) => {
  const v = useComputers.getState().computers.find((c) => c.id === computer)?.appVersion;
  return `DevCat on ${name}${v ? ` (${v})` : ""} is too old for this: it can't list every agent's sessions or copy a conversation. Update DevCat there.`;
};

/** Every agent's sessions of a folder on another computer. An older DevCat there lists Claude Code's
 *  only (`old`: what to tell the user). */
export async function sessionsThere(computer: string, name: string, cwd: string): Promise<AiSessions & { old?: string }> {
  try {
    return await computersApi.call<AiSessions>(computer, "ai_sessions", { cwd });
  } catch (e) {
    if (!notSupported(callError(e))) throw e;
  }
  const l = await computersApi.call<SessionMeta[]>(computer, "claude_sessions", { cwd });
  return { sessions: l.map((s) => ({ ...s, kind: "claude" as const, resume: ["--resume", s.id] })), notes: [], old: tooOld(computer, name) };
}

export async function loadConversation(p: Place, s: AiSession): Promise<AiConversation> {
  if (!p.computer) return api.aiConversation(p.cwd, s);
  try {
    return await computersApi.call<AiConversation>(p.computer, "ai_conversation", { cwd: p.cwd, kind: s.kind, sessionId: s.id, providerId: s.providerId ?? null });
  } catch (e) {
    const msg = callError(e);
    throw notSupported(msg) ? tooOld(p.computer, p.computerName ?? "that computer") : msg;
  }
}

/** Text that comes later on the clipboard. A web view may allow a copy only right after the click, so
 *  the clipboard gets the promise where it takes one. */
async function copyLater(text: Promise<string>) {
  if (typeof ClipboardItem !== "undefined" && navigator.clipboard.write) {
    try {
      await navigator.clipboard.write([new ClipboardItem({ "text/plain": text.then((t) => new Blob([t], { type: "text/plain" })) })]);
      return;
    } catch {
      /* the text failed (thrown again below), or no promise is taken here */
    }
  }
  await navigator.clipboard.writeText(await text);
}

export async function copyConversation(load: () => Promise<AiConversation>) {
  const id = toast.loading("Reading the conversation…");
  try {
    const c = load();
    await copyLater(c.then((x) => x.markdown));
    const { messages, hidden } = await c;
    toast.success(`Copied ${messages} message${messages === 1 ? "" : "s"} as Markdown`, { id, description: hidden ? "Values that look like secrets were replaced by [hidden]." : undefined });
  } catch (e) {
    toast.error(`Couldn't copy the conversation: ${e instanceof Error ? e.message : String(e)}`, { id });
  }
}

/** The kind of agent a tab runs; null for a shell, a container and anything that isn't an agent. */
export function agentKindOf(t: Tab): AiKind | null {
  if (t.type === "claude") return findProvider(useProviders.getState().providers, t.providerId ?? CLAUDE_PROVIDER_ID)?.kind ?? null;
  if (t.type !== "terminal" || !t.computer) return null;
  if (t.agentKind) return t.agentKind as AiKind;
  const program = t.program && programBase(t.program).toLowerCase();
  return (Object.keys(KINDS) as AiKind[]).find((k) => !!program && KINDS[k].program === program) ?? null;
}

/** The session an open tab is on. Throws what to tell the user when that can't be said. */
export async function sessionOfOpenTab(t: Tab): Promise<{ place: Place; session: AiSession }> {
  const kind = agentKindOf(t);
  if (!kind || (t.type !== "claude" && t.type !== "terminal")) throw "This tab has no conversation.";
  if (kind === "cursor" || kind === "custom") throw `DevCat can't read the ${KINDS[kind].label} history.`;
  const label = KINDS[kind].label;
  const session = (id: string): AiSession => ({ id, kind, title: "", messageCount: 0, resume: [] });
  let found: AiSession | null = null;
  let place: Place = { cwd: t.cwd };
  if (t.type === "claude") {
    if (kind === "agent") {
      const id = useAgent.getState().chats[t.id]?.sessionId ?? t.sessionId;
      if (t.ghost) throw "A ghost chat keeps no history. Select its text to copy it.";
      if (id) return { place, session: session(id) };
    } else if (kind === "claude") {
      const id = await detectSession(t.id);
      if (id) return { place, session: { ...session(id), resume: ["--resume", id] } };
    } else {
      const s = useClaude.getState().tabs[t.id];
      const taken = useTabs.getState().tabs.flatMap((o) => (o.type === "claude" && o.id !== t.id && o.resume && o.sessionId ? [o.sessionId] : []));
      const l = await api.aiSessions(t.cwd);
      found = sessionOfTab(l.sessions, { kind, since: s?.launchedAt ?? Date.now(), known: s?.sessionId, providerId: t.providerId, taken });
    }
  } else {
    const computer = t.computer!;
    const name = t.computerName ?? "that computer";
    place = { cwd: t.cwd, computer, computerName: name };
    const pty = remoteTabPty(t.id) ?? t.attach;
    const there = await computersApi.call<AgentsAnswer>(computer, "agents");
    const on = [...runningSessions(there)].find(([, r]) => r.id === pty)?.[0];
    if (on && kind === "claude") return { place, session: { ...session(on), resume: ["--resume", on] } };
    const l = await sessionsThere(computer, name, t.cwd);
    if (l.old && kind !== "claude") throw l.old;
    found = sessionOfTab(l.sessions, { kind, since: there.terminals?.find((r) => r.id === pty)?.startedAt ?? Date.now(), known: on ?? t.args?.[t.args.length - 1], providerId: t.providerId });
  }
  if (!found) throw `DevCat can't tell which ${label} session this tab is on (nothing is said in it yet, or another one in this folder changed too). Pick it in the Sessions list.`;
  return { place, session: found };
}

export const copyTabConversation = (t: Tab) => copyConversation(() => sessionOfOpenTab(t).then(({ place, session }) => loadConversation(place, session)));

/** "Hand over to a bot…": asks which bot goes on with this chat (bots/HandOver.tsx). */
export const handOver = (p: Place, s: AiSession, load = () => loadConversation(p, s)) => useBots.setState({
  handing: { agent: KINDS[s.kind].label, title: s.title, folder: p.cwd, branch: s.gitBranch ?? "", computer: p.computer ?? "", computerName: p.computerName ?? "", load },
});
export function handOverTab(t: Tab) {
  const kind = agentKindOf(t);
  if (!kind || (t.type !== "claude" && t.type !== "terminal")) return;
  handOver({ cwd: t.cwd, ...(t.type === "terminal" ? { computer: t.computer, computerName: t.computerName } : {}) }, { id: "", kind, title: t.title, messageCount: 0, resume: [] },
    () => sessionOfOpenTab(t).then(({ place, session }) => loadConversation(place, session)));
}

/** The resume command of the session a tab is on; its session id for an agent without one. */
export async function copyTabResume(t: Tab) {
  try {
    const { session } = await sessionOfOpenTab(t);
    const cmd = resumeCommand(session, KINDS[session.kind].program);
    await navigator.clipboard.writeText(cmd ?? session.id);
    toast.success(cmd ? `Copied ${cmd}` : `Copied the session id. ${KINDS[session.kind].label} has no command for it.`);
  } catch (e) {
    toast.error(`Couldn't copy it: ${e instanceof Error ? e.message : String(e)}`);
  }
}
