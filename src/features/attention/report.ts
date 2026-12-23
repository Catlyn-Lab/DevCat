// Every window: DevCat Agent chats feed the tab bar (they have no terminal to read), and the backend
// is told what closing the window or quitting would lose (close_guard.rs; it counts terminals itself).
import { invoke } from "@tauri-apps/api/core";
import { useTabs } from "../../store/tabs";
import { useAgent } from "../agent/store";
import { forgetTab, setChatState, useAgentActivity } from "../claude/activity";
import { useClaude } from "../claude/store";
import { chatState } from "./logic";

const sessions = new Map<string, string | null>();

function chats() {
  const all = useAgent.getState().chats;
  for (const [tabId, c] of Object.entries(all)) {
    const same = sessions.get(tabId) === c.sessionId;
    sessions.set(tabId, c.sessionId);
    setChatState(tabId, chatState(c), same);
  }
  for (const tabId of sessions.keys()) {
    if (all[tabId]) continue;
    sessions.delete(tabId);
    setChatState(tabId, { working: false, waiting: false }, false);
  }
}

let sent = "";
function report() {
  const tabs = useTabs.getState().tabs;
  const activity = useAgentActivity.getState().tabs;
  // a closed DevCat Agent tab has no terminal that would forget it (and its badge count)
  const gone = Object.keys(activity).filter((id) => !tabs.some((t) => t.id === id));
  if (gone.length) return gone.forEach(forgetTab); // (which reports again)
  const agent = useAgent.getState().chats;
  const claude = useClaude.getState().tabs;
  // (a terminal tab's program is one of the terminals the backend counts)
  const working = tabs.filter((t) => t.type === "claude" && (activity[t.id]?.working || activity[t.id]?.waiting || agent[t.id]?.shells?.some((s) => s.state === "running") || claude[t.id]?.review.status === "running")).length;
  const unsaved = tabs.filter((t) => t.dirty).length;
  const next = `${working}/${unsaved}`;
  if (next === sent) return;
  sent = next;
  void invoke("window_busy", { working, unsaved }).catch(() => {});
}

let started = false;
export function startAttention() {
  if (started) return;
  started = true;
  useAgent.subscribe(() => { chats(); report(); });
  useAgentActivity.subscribe(report);
  useTabs.subscribe(report);
  useClaude.subscribe(report);
  report(); // (a page loaded again starts with nothing)
}
