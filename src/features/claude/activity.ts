// Is the AI agent in a workspace tab working? Agents run in a real terminal, so this is inferred
// from it: Claude Code animates its terminal title (◐/◑) while it works (✳ when idle), and
// every agent CLI keeps redrawing its status line while busy. Output that isn't the echo of the
// user's typing (or a resize redraw) counts as activity; a quiet terminal is idle.
// When a run ends while the user isn't looking, the tab is marked done, the Dock icon bounces
// (taskbar flashes on Windows) and the Dock badge counts the finished tabs.
// A tab that waits for the user (Claude Code's hooks, a DevCat Agent card) says so until answered.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { create } from "zustand";
import { useTabs } from "../../store/tabs";
import { tabTitle } from "../../tabs/types";
import { answersPrompt } from "../attention/logic";

/** Output within this long after a keystroke / resize is treated as its echo / redraw. */
const ECHO_MS = 350;
/** Activity must last this long before the tab shows "working" (ignores short redraws). */
const START_MS = 900;
/** No activity for this long = idle. */
const IDLE_MS = 2500;
/** Runs shorter than this don't notify when they finish. */
const NOTIFY_MIN_MS = 4000;
/** A permission prompt idles the title before its hook says "waiting": a finished run is announced
 *  only if nothing else happened by then. */
const SETTLE_MS = 1500;

export interface AgentActivity {
  working: boolean;
  /** Finished while the user wasn't looking at the tab. */
  done: boolean;
  /** It asks the user something. */
  waiting: boolean;
  /** When the current run started (working) or the last one ended. */
  since: number;
}

interface ActivityStore {
  tabs: Record<string, AgentActivity>;
}

export const useAgentActivity = create<ActivityStore>(() => ({ tabs: {} }));

const IDLE: AgentActivity = { working: false, done: false, waiting: false, since: 0 };

function patch(tabId: string, p: Partial<AgentActivity>) {
  useAgentActivity.setState((s) => ({ tabs: { ...s.tabs, [tabId]: { ...(s.tabs[tabId] ?? IDLE), ...p } } }));
}

export function useTabActivity(tabId: string): AgentActivity {
  return useAgentActivity((s) => s.tabs[tabId] ?? IDLE);
}

/** Is this tab on screen right now (the user would see it finish)? Set by the tab view. */
const visibleTabs = new Set<string>();

export function setTabVisible(tabId: string, visible: boolean) {
  if (visible) visibleTabs.add(tabId); else visibleTabs.delete(tabId);
  if (visible && document.hasFocus()) markSeen(tabId);
}

export function markSeen(tabId: string) {
  if (useAgentActivity.getState().tabs[tabId]?.done) {
    patch(tabId, { done: false });
    void syncBadge();
  }
}

export function forgetTab(tabId: string) {
  visibleTabs.delete(tabId);
  useAgentActivity.setState((s) => {
    const { [tabId]: _gone, ...rest } = s.tabs;
    return { tabs: rest };
  });
  void syncBadge();
}

async function syncBadge() {
  const n = Object.values(useAgentActivity.getState().tabs).filter((t) => t.done || t.waiting).length;
  try {
    await getCurrentWindow().setBadgeCount(n || undefined);
  } catch { /* not supported on this platform */ }
}

/** Dock bounce (macOS) / taskbar flash (Windows) until the app is activated. */
function bounce() {
  try {
    void getCurrentWindow().requestUserAttention(UserAttentionType.Critical).catch(() => {});
  } catch { /* not supported */ }
}

/** A system notification with the tab's title and nothing else of it (notify/mod.rs `notify_tab`
 *  applies the settings). Another computer's terminal has notes of its own. */
function notify(tabId: string, needsYou: boolean, ranMs: number) {
  if (document.hasFocus()) return;
  const tab = useTabs.getState().tabs.find((t) => t.id === tabId);
  if (!tab || (tab.type === "terminal" && tab.computer) || (tab.type === "claude" && tab.ghost)) return;
  void invoke("notify_tab", { title: tabTitle(tab), needsYou, ranMs: Math.round(ranMs) }).catch(() => {});
}

/** Counts a tab's finished runs: only the latest is announced. */
const runs = new Map<string, number>();

function finished(tabId: string, ranMs: number) {
  const now = useAgentActivity.getState().tabs[tabId];
  // stopped to ask, not finished
  if (now?.waiting) return patch(tabId, { working: false, since: Date.now() });
  const seen = visibleTabs.has(tabId) && document.hasFocus();
  const run = (runs.get(tabId) ?? 0) + 1;
  runs.set(tabId, run);
  patch(tabId, { working: false, done: !seen, since: Date.now() });
  if (seen) return;
  setTimeout(() => {
    const later = useAgentActivity.getState().tabs[tabId];
    if (later && !later.working && !later.waiting && runs.get(tabId) === run) notify(tabId, false, ranMs);
  }, SETTLE_MS);
  if (ranMs < NOTIFY_MIN_MS) return;
  void syncBadge();
  if (!document.hasFocus()) bounce();
}

export function setWaiting(tabId: string, waiting: boolean) {
  if (!!useAgentActivity.getState().tabs[tabId]?.waiting === waiting) return;
  patch(tabId, waiting ? { waiting, done: false } : { waiting });
  void syncBadge();
  if (!waiting) return;
  notify(tabId, true, 0);
  if (!document.hasFocus()) bounce();
}

/** A DevCat Agent chat's state (it has no terminal to read it from). `finishes`: false when a turn
 *  that stopped isn't one that finished (the tab went on to another chat). */
const chatStarted = new Map<string, number>();
export function setChatState(tabId: string, s: { working: boolean; waiting: boolean }, finishes: boolean) {
  const started = chatStarted.get(tabId);
  if (s.working || s.waiting) {
    if (started === undefined) chatStarted.set(tabId, Date.now());
    setWaiting(tabId, s.waiting);
    const now = useAgentActivity.getState().tabs[tabId];
    if (!!now?.working !== s.working) patch(tabId, s.working ? { working: true, done: false, since: Date.now() } : { working: false });
    return;
  }
  chatStarted.delete(tabId);
  setWaiting(tabId, false);
  if (started === undefined) return;
  if (finishes) finished(tabId, Date.now() - started);
  else patch(tabId, { working: false });
}

// Claude Code's hooks (notify/hooks.rs) say which terminal waits for the user.
interface HookStatus { ptyId: string; status: "working" | "idle" | "waiting"; lastTurnMs?: number | null }
const byPty = new Map<string, { tabId: string; quiet: boolean; inTurn: boolean }>();

function hook(s: HookStatus) {
  const t = byPty.get(s.ptyId);
  if (!t) return;
  setWaiting(t.tabId, s.status === "waiting");
  // a terminal tab isn't marked finished by its output: a turn the hooks followed marks it
  if (t.quiet && t.inTurn && s.status === "idle") finished(t.tabId, s.lastTurnMs ?? 0);
  t.inTurn = s.status !== "idle";
}

let listening = false;
/** Tab `tabId` shows terminal `ptyId` of this computer. `quiet`: its output doesn't mark it finished.
 *  Returns the cleanup. */
export function followPty(tabId: string, ptyId: string, quiet = false): () => void {
  if (!listening) {
    listening = true;
    void listen<HookStatus>("agent-status", (e) => hook(e.payload)).catch(() => {});
  }
  const entry = { tabId, quiet, inTurn: false };
  byPty.set(ptyId, entry);
  // already waiting (the page was loaded again)
  void invoke<HookStatus[]>("agents_status")
    .then((all) => { const s = all.find((x) => x.ptyId === ptyId); if (s && byPty.get(ptyId) === entry) hook(s); })
    .catch(() => {});
  return () => {
    if (byPty.get(ptyId) !== entry) return;
    byPty.delete(ptyId);
    setWaiting(tabId, false);
  };
}

// Coming back to the window clears "done" on the tab being shown.
window.addEventListener("focus", () => {
  for (const id of visibleTabs) markSeen(id);
});

/** Feeds one terminal's events into the activity state of `tabId`. */
export class ActivityDetector {
  private lastInput = 0;
  private burstStart = 0;
  private lastActivity = 0;
  private working = false;
  private workStart = 0;
  /** The program reports busy/idle through the title (Claude Code); trust it over output. */
  private titleMode = false;
  private timer: ReturnType<typeof setTimeout> | null = null;

  /** `quiet`: only say whether it works; a finished run isn't marked or announced. */
  constructor(private tabId: string, private quiet = false) {}

  input(data = "") {
    this.lastInput = Date.now();
    if (answersPrompt(data)) setWaiting(this.tabId, false);
  }
  resize() { this.lastInput = Date.now(); }

  output(bytes: number) {
    if (this.titleMode || bytes === 0) return;
    const now = Date.now();
    if (now - this.lastInput < ECHO_MS) return;
    if (now - this.lastActivity > IDLE_MS) this.burstStart = now;
    this.lastActivity = now;
    if (!this.working && now - this.burstStart >= START_MS) this.start(now);
    this.armIdle();
  }

  /** Claude Code animates its title with ◐/◑ while working and shows ✳ when idle; braille
   *  spinner frames (⠋⠙…) are what other CLIs use. */
  title(t: string) {
    const ch = t.trim().codePointAt(0) ?? 0;
    const spinner = ch === 0x25d0 || ch === 0x25d1 || (ch >= 0x2800 && ch <= 0x28ff);
    const idle = ch === 0x2733;
    if (!spinner && !idle) return;
    this.titleMode = true;
    if (spinner && !this.working) this.start(Date.now());
    else if (idle && this.working) this.stop();
  }

  /** Terminal bell: many agents ring it when they finish or need input. */
  bell() {
    if (this.working) this.stop();
  }

  exit() {
    if (this.working) this.stop();
    this.titleMode = false;
  }

  dispose() {
    if (this.timer) clearTimeout(this.timer);
    forgetTab(this.tabId);
  }

  private start(now: number) {
    this.working = true;
    this.workStart = now;
    patch(this.tabId, { working: true, done: false, waiting: false, since: now });
    void syncBadge();
  }

  private stop() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.working = false;
    if (this.quiet) patch(this.tabId, { working: false, since: Date.now() });
    else finished(this.tabId, Date.now() - this.workStart);
  }

  private armIdle() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = null;
      if (this.working && !this.titleMode) this.stop();
    }, IDLE_MS);
  }
}
