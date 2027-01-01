// Remote access status shared by the title-bar button, the Mobile dialog and the pairing prompt.
// The backend broadcasts "remote-status" on every change; we read it once and then follow it.
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { create } from "zustand";
import { isFallbackWindow } from "../../lib/windows";
import { useTabs } from "../../store/tabs";
import { basename, chatTabTitle, claudeTabKey } from "../claude/open";
import { mobileApi, type OldBackground, type PtyInfo, type RemoteStatus } from "./api";

export type MobileTab = "remote" | "notify" | "activity" | "help";

interface MobileStore {
  /** The DevCat in the background is from before an update (OldBackground.tsx). */
  old: OldBackground | null;
  status: RemoteStatus | null;
  open: boolean;
  tab: MobileTab;
  show: (tab?: MobileTab) => void;
  close: () => void;
  setStatus: (s: RemoteStatus) => void;
}

export const useMobile = create<MobileStore>((set) => ({
  old: null,
  status: null,
  open: false,
  tab: "remote",
  show: (tab) => set((s) => ({ open: true, tab: tab ?? s.tab })),
  close: () => set({ open: false }),
  setStatus: (status) => set({ status }),
}));

/** A terminal a phone started gets a tab here too, in the background (nothing is switched to, the
 *  window isn't raised): the same live program, so the work can go on at the computer. Closing the
 *  tab only stops showing it; the program belongs to the phone's session. */
export function showPhoneTerminal(p: PtyInfo) {
  const who = p.origin.replace(/^(phone|computer):/, "");
  useTabs.getState().openBackground(
    { type: "terminal", cwd: p.cwd, program: p.program, attach: p.id },
    `${p.agent ? p.program : "Terminal"} · ${basename(p.cwd)} (${who})`,
    `phone-pty:${p.id}`,
  );
}

/** The same for a DevCat Agent chat a phone started: its tab is the chat, joined while it runs. */
export function showPhoneChat(c: { sessionId: string; cwd: string; title: string; providerId: string; providerName: string }) {
  const tabs = useTabs.getState();
  const key = claudeTabKey(c.cwd, c.sessionId);
  tabs.openBackground(
    { type: "claude", cwd: c.cwd, sessionId: c.sessionId, view: "chat", providerId: c.providerId },
    c.title.trim() ? chatTabTitle(c.cwd, c.title) : `${basename(c.cwd)} · ${c.providerName}`,
    key,
  );
}

let started = false;
/** Subscribe once per window. */
export function startMobileStatus() {
  if (started) return;
  started = true;
  mobileApi.status().then((s) => useMobile.getState().setStatus(s)).catch(() => {});
  void listen<RemoteStatus>("remote-status", (e) => useMobile.getState().setStatus(e.payload));
  // only one window opens the tab and toast (every window gets the event): the main one, if it's open
  void listen<PtyInfo>("remote-pty-opened", async (e) => {
    if (!(await isFallbackWindow())) return;
    const p = e.payload;
    const who = p.origin.replace(/^(phone|computer):/, "");
    const folder = p.cwd.split(/[\\/]/).filter(Boolean).pop() ?? p.cwd;
    showPhoneTerminal(p);
    toast.info(`${who} started ${p.agent ? "an agent" : p.program} in ${folder}`, { description: "It's open in a tab here too. It runs on this computer and keeps running if the phone disconnects or you close the tab." });
  });
  void listen<{ sessionId: string; cwd: string; title: string; providerId: string; providerName: string; origin: string }>("remote-chat-opened", async (e) => {
    if (!(await isFallbackWindow())) return;
    const c = e.payload;
    showPhoneChat(c);
    toast.info(`${c.origin.replace(/^phone:/, "")} started a chat in ${basename(c.cwd)}`, { description: "It's open in a tab here too. It keeps running if you close the tab." });
  });
}
