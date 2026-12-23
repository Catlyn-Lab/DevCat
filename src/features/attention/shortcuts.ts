// The tab shortcuts (logic.ts `tabKey`): close, next / previous, ⌘1–⌘9, reopen, and jump to the tab
// that needs the user. On macOS ⌘W is the app menu's "Close Tab" item (windows.rs).
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { dialogOpen } from "../../components/ui";
import { IS_MAC } from "../../lib/windows";
import { useTabs } from "../../store/tabs";
import { paneTabs } from "../../store/panes";
import { useAgentActivity } from "../claude/activity";
import { reopenTab } from "./closedTabs";
import { nextAttention, stepTab, tabAt, tabKey, tabStatus, type TabKey } from "./logic";

/** A dialog, or a view that covers the window: the tabs behind it take no shortcut. */
const covered = () => dialogOpen() || !!document.querySelector("[data-overlay]");

/** Give the keyboard to the tab just shown, so the next key doesn't go to the one that left. */
function focusShown() {
  requestAnimationFrame(() => requestAnimationFrame(() => {
    const s = useTabs.getState();
    const host = s.activeId ? document.querySelector<HTMLElement>(`[data-tab-host="${CSS.escape(s.activeId)}"]`) : null;
    // (a question about the close keeps the keyboard)
    if (!host || dialogOpen() || host.contains(document.activeElement)) return;
    const seen = [...host.querySelectorAll<HTMLElement>(".xterm-helper-textarea, .monaco-editor textarea")].find((el) => el.offsetParent !== null);
    (seen ?? host).focus({ preventScroll: true });
  }));
}

let closedAt = 0;
function closeActive() {
  // a held key repeats through the menu too: one tab per press, and never the window with it
  const now = Date.now();
  const repeated = now - closedAt < 300;
  closedAt = now;
  if (repeated) return;
  const s = useTabs.getState();
  // a window with no tab left closes; one whose tabs focus mode hides keeps them
  if (!s.tabs.length) return void getCurrentWindow().close().catch(() => {});
  if (!s.activeId || s.hidden[s.activeId]) return;
  // like the ✕, with its questions. A cell being edited is kept by losing the focus, which a key
  // doesn't do, so let it go first
  const id = s.activeId;
  (document.activeElement as HTMLElement | null)?.blur?.();
  requestAnimationFrame(() => {
    useTabs.getState().close(id);
    focusShown();
  });
}

function run(k: TabKey) {
  const s = useTabs.getState();
  if (k.do === "close") return closeActive();
  if (k.do === "reopen") return void reopenTab().then(focusShown);
  let to: string | null;
  if (k.do === "jump") {
    const activity = useAgentActivity.getState().tabs;
    to = nextAttention(s.tabs.filter((t) => !s.hidden[t.id]).map((t) => t.id), s.activeId, (id) => tabStatus(activity[id]));
  } else {
    const ids = paneTabs(s.tabs.map((t) => t.id), s, s.focusedPane).filter((id) => !s.hidden[id]);
    to = k.do === "step" ? stepTab(ids, s.activeId, k.by) : tabAt(ids, k.n);
  }
  if (!to) return;
  s.activate(to);
  focusShown();
}

/** Returns the cleanup. */
export function installTabShortcuts(): () => void {
  const handle = (e: KeyboardEvent, close: boolean) => {
    // a key an editor took for itself stays its
    if (e.defaultPrevented || covered()) return;
    const k = tabKey(e, IS_MAC, !!(e.target as HTMLElement | null)?.closest?.(".xterm"));
    if (!k || (k.do === "close") !== close) return;
    e.preventDefault();
    e.stopPropagation();
    if (!e.repeat || k.do === "step") run(k);
  };
  // close: after the focused editor saw the key; the others: before a terminal does
  const early = (e: KeyboardEvent) => handle(e, false);
  const late = (e: KeyboardEvent) => handle(e, true);
  window.addEventListener("keydown", early, true);
  window.addEventListener("keydown", late);
  const menu = getCurrentWebviewWindow().listen("menu-close-tab", () => { if (!covered()) closeActive(); }).catch(() => null);
  return () => {
    window.removeEventListener("keydown", early, true);
    window.removeEventListener("keydown", late);
    void menu.then((off) => off?.());
  };
}
