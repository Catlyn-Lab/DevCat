// The chat tabs' colors (./tabColors.ts) in this window, saved per computer (localStorage, shared by
// all DevCat windows).
import { create } from "zustand";
import type { Tab } from "../../tabs/types";
import { adopt, carry, parseSaved, setColor, type TabColors } from "./tabColors";

const KEY = "devcat.tabColors";

function load(): Record<string, string> {
  try { return parseSaved(localStorage.getItem(KEY)); } catch { return {}; }
}

export const useTabColors = create<TabColors>(() => ({ saved: load(), pending: {} }));

window.addEventListener("storage", (e) => { if (e.key === KEY) useTabColors.setState({ saved: load() }); });

/** Apply a change on what is stored now (another window may have written since). */
function change(f: (c: TabColors) => TabColors) {
  const now = { saved: load(), pending: useTabColors.getState().pending };
  const next = f(now);
  if (next === now) return;
  useTabColors.setState(next);
  try { localStorage.setItem(KEY, JSON.stringify(next.saved)); } catch { /* private mode */ }
}

const ghost = (t: Tab) => t.type === "claude" && !!t.ghost;

export const setTabColor = (tab: Tab, sessionId: string | null, color: string | null) => change((c) => setColor(c, tab.id, sessionId, color, !ghost(tab)));

export const adoptTabColor = (tab: Tab, sessionId: string) => {
  if (useTabColors.getState().pending[tab.id]) change((c) => adopt(c, tab.id, sessionId, !ghost(tab)));
};

export const carryTabColor = (from: string | null, to: string) => change((c) => carry(c, from, to));
