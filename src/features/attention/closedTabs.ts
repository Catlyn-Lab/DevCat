// Reopen closed tab (⇧⌘T): the tabs the user closed in this window, newest last (logic.ts
// `reopenSpec` decides what can come back).
import { toast } from "sonner";
import { setClosedListener, useTabs } from "../../store/tabs";
import type { Tab } from "../../tabs/types";
import { useAgent } from "../agent/store";
import { detectSession, useClaude } from "../claude/store";
import { reopenSpec } from "./logic";

const KEEP = 20;
const closed: Promise<Tab | null>[] = [];
/** What a query's editor holds, ahead of the tab's debounced copy. */
const texts = new Map<string, string>();
export const noteQueryText = (tabId: string, text: string) => void texts.set(tabId, text);

/** The chat an AI workspace tab is on (asked before the tab unmounts). */
async function sessionOf(tab: Tab): Promise<string | null> {
  if (tab.type !== "claude") return null;
  const chat = useAgent.getState().chats[tab.id];
  if (chat) return chat.items.length ? chat.sessionId : null;
  const t = useClaude.getState().tabs[tab.id];
  if (!t) return tab.sessionId ?? null; // never opened
  return t.isClaude || t.isCursor ? detectSession(tab.id) : null;
}

setClosedListener((tab) => {
  const text = texts.get(tab.id);
  texts.delete(tab.id);
  closed.push(sessionOf(tab).then((s) => reopenSpec(tab, s, text), () => null));
  if (closed.length > KEEP) closed.shift();
});

let busy = false;
export async function reopenTab() {
  if (busy) return;
  busy = true;
  try {
    while (closed.length) {
      const tab = await closed.pop()!;
      if (!tab) continue;
      const { id, title, customTitle, ...spec } = tab;
      const s = useTabs.getState();
      // its chat is open again already: show that one
      const there = spec.type === "claude" && spec.sessionId ? s.tabs.find((t) => t.type === "claude" && t.sessionId === spec.sessionId) : undefined;
      if (there) return s.activate(there.id);
      // a keyed tab (a table, a file) keeps its key, so it isn't opened twice; a numbered one gets a new one
      const opened = s.open(spec, title, id.startsWith(`${tab.type}-`) && /-\d+$/.test(id) ? undefined : id);
      if (customTitle) useTabs.getState().rename(opened, customTitle);
      return;
    }
    toast.info("No closed tab to reopen");
  } finally {
    busy = false;
  }
}
