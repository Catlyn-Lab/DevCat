// The agent sessions of this window a review can be linked to (Claude Code terminals and DevCat Agent
// chats), and how a message gets there.
import { useMemo } from "react";
import { api } from "../../lib/api";
import { stripControls } from "../../lib/controls";
import { isRemote } from "../../lib/remotePath";
import { useTabs } from "../../store/tabs";
import type { Tab } from "../../tabs/types";
import { send as sendToChat, useAgent } from "../agent/store";
import { useAgentActivity } from "../claude/activity";
import { asksSomething, justTyped, mayHaveDraft, screenOf, stopped, lastTyped } from "../claude/screen";
import { submitPaste, useClaude } from "../claude/store";
import { basename } from "../claude/util";

export interface Session {
  tabId: string;
  kind: "pty" | "agent";
  /** The terminal's or the chat's id: another one in the same tab is another session. */
  id: string;
  label: string;
  folder: string;
}

type ClaudeTabs = ReturnType<typeof useClaude.getState>["tabs"];
type Chats = ReturnType<typeof useAgent.getState>["chats"];

function list(tabs: Tab[], claude: ClaudeTabs, chats: Chats): Session[] {
  return tabs.flatMap((t): Session[] => {
    // (nothing of a ghost chat is kept, and it has no review tools)
    if (t.type !== "claude" || t.ghost) return [];
    const chat = chats[t.id], term = claude[t.id];
    if (chat?.sessionId) return [{ tabId: t.id, kind: "agent", id: chat.sessionId, label: `DevCat Agent · ${basename(t.cwd)}`, folder: t.cwd }];
    if (term?.ptyId && term.isClaude) return [{ tabId: t.id, kind: "pty", id: term.ptyId, label: `Claude Code · ${basename(t.cwd)}`, folder: t.cwd }];
    return [];
  });
}

export const sessions = () => list(useTabs.getState().tabs, useClaude.getState().tabs, useAgent.getState().chats);

/** Is this session still there? Its tab may run another one by now. */
export function useSessionAlive(s: Session | null): boolean {
  const tabs = useTabs((x) => x.tabs);
  const pty = useClaude((x) => (s ? x.tabs[s.tabId]?.ptyId : null));
  const chat = useAgent((x) => (s ? x.chats[s.tabId]?.sessionId : null));
  return useMemo(() => !!s && tabs.some((t) => t.id === s.tabId) && (s.kind === "agent" ? chat : pty) === s.id, [s, tabs, pty, chat]);
}

/** Sent; "busy" / "asking" / "draft" (the user's own text may be in the prompt): not now, try again; "gone": the session ended. */
export type Delivery = "sent" | "busy" | "asking" | "draft" | "gone";

/**
 * A DevCat Agent chat queues a message while it works. In a terminal it's typed, with Enter: only while
 * Claude Code sits at its empty turn. While it works it may ask for a permission at any moment, and a
 * typed "1" or Enter would answer that. So the message waits here until the turn is over, and until the
 * prompt is surely empty: Enter would send what the user began to write there.
 */
export async function deliver(s: Session, text: string): Promise<Delivery> {
  if (!sessions().some((x) => x.tabId === s.tabId && x.id === s.id)) return "gone";
  // images are listed by their path: on an SSH host they're copied there
  const say = stripControls(isRemote(s.folder) ? await api.reviewTextFor(s.folder, text) : text);
  if (s.kind === "agent") return (await sendToChat(s.tabId, say, [], false)) ? "sent" : "gone";
  const hook = (await api.agentsStatus().catch(() => [])).find((a) => a.ptyId === s.id);
  const screen = screenOf(s.tabId);
  const status = hook && stopped(hook, useAgentActivity.getState().tabs[s.tabId], screen.text, Date.now(), lastTyped(s.tabId)) ? "idle" : hook?.status;
  if (status === "waiting" || asksSomething(screen.text)) return "asking";
  if (status === "working" || useAgentActivity.getState().tabs[s.tabId]?.working) return "busy";
  if (justTyped(s.tabId) || mayHaveDraft(screen)) return "draft";
  return (await submitPaste(s.tabId, s.id, say)) ? "sent" : "gone";
}
