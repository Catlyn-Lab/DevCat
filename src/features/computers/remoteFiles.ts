// Files and notifications of another computer this one drives (docs/remote-computers.md, PR 3).
// A file of that computer opens as a read-only copy fetched in Rust (`computers_open_file`); an agent
// there that opens a file sends it here by itself ("opened-files" with `copyOf`). A click on a
// notification from there ("computer-note-open") shows that terminal.
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { IS_MAIN_WINDOW } from "../../lib/windows";
import { openTab, useTabs } from "../../store/tabs";
import { KINDS } from "../claude/providers";
import { findRemoteTab } from "../terminal/ptyBackend";
import { callError, computersApi, type RemoteCopy } from "./api";
import { baseName, programLabel, remoteTabKey, remoteTitle, type RunningTerminal } from "./running";
import { useComputers } from "./store";

/** The tab key of a copy: one tab per file of a computer, whatever copy shows it. */
export const copyTabKey = (c: RemoteCopy): string => `file@${c.computer}:${c.remotePath}`;

/** Show a copy in its tab (a new one, or the open one, which loads the new copy). */
export function openRemoteCopy(c: RemoteCopy) {
  const key = copyTabKey(c);
  const fetchedAt = Date.now();
  if (useTabs.getState().tabs.some((t) => t.id === key)) useTabs.getState().update(key, { path: c.path, root: c.root, copyOf: c, fetchedAt } as never);
  openTab({ type: "file", path: c.path, root: c.root, copyOf: c, fetchedAt }, `${baseName(c.remotePath)} · ${c.computerName}`, key);
}

/** Fetch `path` of `computer` and show it; a refusal or failure shows as a toast. */
export async function openComputerFile(computer: string, computerName: string, path: string) {
  const id = toast.loading(`Getting ${baseName(path)} from ${computerName}…`);
  try {
    openRemoteCopy(await computersApi.openFile(computer, path));
    toast.dismiss(id);
  } catch (e) {
    toast.error(callError(e), { id });
  }
}

/** Open (or show) the terminal a notification from `computer` is about. */
async function openNoted(computer: string, open: { kind?: string; ptyId?: string } | null) {
  if (open?.kind !== "terminal" || !open.ptyId) return;
  const shown = findRemoteTab(computer, open.ptyId);
  if (shown) return void useTabs.getState().activate(shown);
  const c = useComputers.getState().computers.find((x) => x.id === computer);
  if (!c) return;
  try {
    const r = await computersApi.call<{ terminals?: RunningTerminal[] }>(computer, "agents");
    const t = r.terminals?.find((x) => x.id === open.ptyId);
    if (!t) return void toast(`That terminal on ${c.name} has ended`);
    const label = programLabel(t.program, KINDS);
    openTab({ type: "terminal", cwd: t.cwd, computer, computerName: c.name, program: t.program, attach: t.id, agentLabel: label }, remoteTitle(label, t.cwd, c.name), remoteTabKey(computer, t.id));
  } catch (e) {
    toast.error(callError(e));
  }
}

let started = false;
/** Subscribe once, in the main window (the events go to every window). */
export function startRemoteFiles() {
  if (started || !IS_MAIN_WINDOW) return;
  started = true;
  void listen<{ computer: string; path: string; error: string }>("computer-open-failed", (e) => {
    const name = useComputers.getState().computers.find((c) => c.id === e.payload.computer)?.name ?? "the other computer";
    toast.error(`${baseName(e.payload.path)} from ${name} didn't open: ${e.payload.error}`);
  });
  void listen<{ computer: string; open: { kind?: string; ptyId?: string } | null }>("computer-note-open", (e) => void openNoted(e.payload.computer, e.payload.open));
}
