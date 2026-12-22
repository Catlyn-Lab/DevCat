// What needs the user in the tab bar, the tab shortcuts, and which closed tabs can come back.
// Pure (checked by logic.check.ts): activity.ts, shortcuts.ts and closedTabs.ts use it.
import type { Tab } from "../../tabs/types";

export type TabStatus = "waiting" | "working" | "finished" | null;

/** Waiting for the user wins over working; a finished run shows once nothing else does. */
export function tabStatus(a: { working?: boolean; waiting?: boolean; done?: boolean } | undefined): TabStatus {
  return a?.waiting ? "waiting" : a?.working ? "working" : a?.done ? "finished" : null;
}

/** The next tab after `active` (wrapping) that needs the user, else the next one that finished. */
export function nextAttention(ids: string[], active: string | null, status: (id: string) => TabStatus): string | null {
  const at = active ? ids.indexOf(active) : -1;
  const order = [...ids.slice(at + 1), ...ids.slice(0, at + 1)].filter((id) => id !== active);
  return order.find((id) => status(id) === "waiting") ?? order.find((id) => status(id) === "finished") ?? null;
}

/** The tab `by` places from the active one, wrapping. */
export function stepTab(ids: string[], active: string | null, by: 1 | -1): string | null {
  if (!ids.length) return null;
  const at = active ? ids.indexOf(active) : -1;
  if (at < 0) return by > 0 ? ids[0] : ids[ids.length - 1];
  return ids[(at + by + ids.length) % ids.length];
}

/** ⌘1–⌘8: that tab; ⌘9: the last one, like a browser. */
export const tabAt = (ids: string[], n: number): string | null => (n === 9 ? ids[ids.length - 1] : ids[n - 1]) ?? null;

export type TabKey = { do: "close" } | { do: "reopen" } | { do: "jump" } | { do: "step"; by: 1 | -1 } | { do: "at"; n: number };
type Key = { key: string; code: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean };

/** The tab shortcut a key press is. On macOS ⌘W belongs to the app menu (windows.rs), and elsewhere
 *  Ctrl+W and Ctrl+1–9 stay with a focused terminal. */
export function tabKey(e: Key, mac: boolean, inTerminal: boolean): TabKey | null {
  if (e.altKey) return null; // (AltGr is Ctrl+Alt)
  if (e.code === "Tab" && e.ctrlKey && !e.metaKey) return { do: "step", by: e.shiftKey ? -1 : 1 };
  if (mac ? !e.metaKey || e.ctrlKey : !e.ctrlKey || e.metaKey) return null;
  const k = e.key.toLowerCase();
  if (e.shiftKey) {
    if (k === "t") return { do: "reopen" };
    if (k === "j") return { do: "jump" };
    if (mac && (e.code === "BracketRight" || e.code === "BracketLeft")) return { do: "step", by: e.code === "BracketRight" ? 1 : -1 };
    return null;
  }
  if (!mac && inTerminal) return null;
  if (!mac && k === "w") return { do: "close" };
  const digit = /^Digit([1-9])$/.exec(e.code);
  return digit ? { do: "at", n: Number(digit[1]) } : null;
}

/** A key typed into a terminal that answers its prompt: Enter, Esc, Ctrl+C or an option's number.
 *  (A refused permission sends no hook, so this is what ends its "needs you".) */
export const answersPrompt = (data: string): boolean => data === "\r" || data === "\x1b" || data === "\x03" || /^[1-9]$/.test(data);

/** A DevCat Agent chat: it waits while a permission, question or plan card does. */
export function chatState(c: { busy: boolean; items: { kind: string; status?: string }[] }): { working: boolean; waiting: boolean } {
  const waiting = c.busy && c.items.some((i) => i.kind === "tool" && (i.status === "approval" || i.status === "question" || i.status === "plan"));
  return { working: c.busy && !waiting, waiting };
}

/** What can come back after its tab was closed, with nothing started that the user didn't ask for
 *  and no second copy of anything still running. `session`: the chat an AI tab was on (null: none);
 *  `text`: what a query's editor held. */
export function reopenSpec(tab: Tab, session: string | null, text?: string): (Tab & { id: string }) | null {
  switch (tab.type) {
    case "welcome":
      return null;
    case "query": {
      const { autoRun: _run, ...t } = tab;
      return { ...t, initialSql: text ?? t.initialSql };
    }
    case "terminal":
      // a program, another computer's or a phone's terminal isn't started again
      if (tab.computer || tab.program || (tab.attach && !tab.own)) return null;
      return { ...tab, attach: undefined, own: undefined };
    case "claude":
      if (tab.ghost || (!session && !tab.resume?.length)) return null;
      return { ...tab, sessionId: session };
    case "review": {
      const { agentTab: _tab, agentKnows: _knows, ...t } = tab;
      return { ...t, dirty: false };
    }
    case "network":
      return tab.profileId ? { ...tab, importPath: undefined, dirty: false } : null;
    default:
      // (the edits of another kind were discarded when it closed)
      return { ...tab, dirty: false };
  }
}
