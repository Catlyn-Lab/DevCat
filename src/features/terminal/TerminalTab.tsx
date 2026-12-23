// A terminal tab: a login shell in a folder (local, or on an SSH host / saved SSH session), on its
// own, apart from any agent chat. Closing the tab ends the shell (on another computer: closeTab.ts).
import { useEffect, useRef, useState } from "react";
import { useTabVisible, useTabs } from "../../store/tabs";
import { tabTitle, type Tab } from "../../tabs/types";
import { TerminalPane } from "../claude/TerminalPane";
import { followPty, setTabVisible, useTabActivity } from "../claude/activity";
import { useCloseConfirm } from "../connections/dialogs";
import clsx from "clsx";
import { Monitor } from "lucide-react";
import { useRemoteClose } from "../computers/closeTab";
import { closeHint } from "../computers/closing";
import { pathText, programBase } from "../computers/running";
import { shownState, useComputers } from "../computers/store";
import { QuickBar } from "./QuickBar";
import { forgetRemoteTab, noteRemoteTab } from "./ptyBackend";

type TerminalTabT = Extract<Tab, { type: "terminal" }>;

export default function TerminalTab({ tab }: { tab: TerminalTabT }) {
  // on screen (fitted, drawing) vs where the user is (takes the keyboard): with split panes they differ
  const visible = useTabVisible(tab.id);
  const focused = useTabs((s) => s.activeId === tab.id) && visible;
  const [pty, setPtyState] = useState<string | null>(null);
  // no terminal yet (the open call is on its way), unlike one that ended
  const [starting, setStarting] = useState(true);
  const setPty = (id: string | null) => { setPtyState(id); setStarting(false); };
  // The tab shows the title the program sets (a shell's user@host:dir, Claude Code's task), like
  // a terminal app's tab; back to the session's name when there's none. Windows' console starts a
  // program's title as its own path (an SSH session's ssh.exe, a Docker shell's docker.exe), and
  // keeps it while nothing sets one (tmux doesn't, by default): that's no name either.
  const name = useRef(tab.title).current;
  const onTitle = (t: string) => {
    const own = !!tab.program && t.trim().toLowerCase().startsWith(tab.program.toLowerCase());
    const title = (!own && !isProgramPath(t.trim()) && t.trim()) || name;
    // a terminal on another computer says which one: `zsh · akbars-macbook-pro`
    useTabs.getState().update(tab.id, { title: tab.computer && tab.computerName && title !== name ? `${title} · ${tab.computerName}` : title });
  };
  // closing ends the program (not one it is only attached to): ask while it's printing
  const working = useTabActivity(tab.id).working;
  useCloseConfirm(tab.id, working && (!tab.attach || !!tab.own) && !tab.computer, { title: "Close while it's working?", message: "Closing the tab ends the program running in this terminal.", confirmLabel: "End & close", danger: true });
  // an agent run by hand in this shell: its hooks mark the tab when it asks or finishes
  useEffect(() => (pty && !tab.computer ? followPty(tab.id, pty, true) : undefined), [tab.id, tab.computer, pty]);
  useEffect(() => {
    setTabVisible(tab.id, visible);
    return () => setTabVisible(tab.id, false);
  }, [tab.id, visible]);
  // on another computer: ended there, or asked about first (it works, or isn't this computer's own)
  const shown = pty ?? (starting ? tab.attach ?? null : null);
  const own = !tab.attach || tab.mine === true;
  useRemoteClose({ id: tab.id, title: tabTitle(tab), computer: tab.computer, computerName: tab.computerName, pty: shown, starting: starting && !tab.attach, own, working });
  // the tab menu (Move to new window) needs to know which terminal on the other computer this tab shows
  useEffect(() => {
    if (!tab.computer) return;
    noteRemoteTab(tab.id, tab.computer, shown);
    return () => forgetRemoteTab(tab.id);
  }, [tab.id, tab.computer, shown]);
  return (
    // no background: the terminal draws on the work area's (Appearance → Terminal)
    <div className="flex h-full flex-col">
      {tab.computer && <ComputerBadge computer={tab.computer} name={tab.computerName} own={own} origin={tab.origin} />}
      <div className="min-h-0 flex-1">
        <TerminalPane cwd={tab.cwd} program={tab.program ?? null} providerId={tab.providerId} getArgs={tab.args ? async () => tab.args! : undefined} name={paneName(tab)} visible={visible} focus={focused} attachId={tab.attach} own={tab.own} computer={tab.computer} computerName={tab.computerName} shiftEnterNewline={(!!tab.computer || !!tab.own) && isClaude(tab)} onPty={setPty} onStart={() => setStarting(true)} onTitle={onTitle} activityId={tab.id} activityQuiet />
      </div>
      <QuickBar ptyId={pty} cwd={tab.cwd} computer={tab.computer} />
    </div>
  );
}

/** Claude Code's prompt takes ESC CR for a new line; other agents have their own keys. */
function isClaude(tab: TerminalTabT): boolean {
  return tab.agentKind ? tab.agentKind === "claude" : !!tab.program && programBase(tab.program).toLowerCase() === "claude";
}

/** The strip above a terminal on another computer: which one, how the connection travels (direct /
 *  relay, round-trip time), and what closing the tab does. */
function ComputerBadge({ computer, name, own, origin }: { computer: string; name?: string; own: boolean; origin?: string }) {
  const c = useComputers((s) => s.computers.find((x) => x.id === computer));
  const conn = useComputers((s) => s.conn[computer]);
  const path = useComputers((s) => s.paths[computer]);
  const state = c ? shownState(c, conn) : "offline";
  const text = state === "online" ? pathText(path) : state === "removed" ? "removed" : state === "connecting" ? "connecting…" : "offline";
  return (
    <div className="flex shrink-0 items-center gap-1.5 border-b border-line px-2.5 py-0.5 text-[11px] text-muted" title={path ? `Connection to ${name ?? "the computer"}: ${pathText(path)}` : undefined}>
      <span className={clsx("size-1.5 rounded-full", state === "online" ? "bg-ok" : state === "connecting" ? "animate-pulse bg-warn" : state === "removed" ? "bg-danger" : "bg-faint")} />
      <Monitor className="size-3" />
      <span className="truncate">{name ?? "Another computer"}</span>
      {text && <span className="shrink-0 text-faint">· {text}</span>}
      <span className={clsx("truncate", c?.access === "readonly" ? "text-warn" : "text-faint")} title="The tab menu's Detach closes the tab and leaves the program running there">· {closeHint({ name: name ?? "the computer", readonly: c?.access === "readonly", own, origin })}</span>
    </div>
  );
}

/** What the exit line calls the program. */
function paneName(tab: TerminalTabT): string {
  if (tab.agentLabel) return tab.agentLabel;
  if (tab.computer && tab.providerId) return tab.program ? programBase(tab.program) : "agent";
  if (tab.attach || tab.computer) return tab.program?.split(/[\\/]/).pop()?.replace(/\.exe$/i, "") || "shell";
  return tab.program ? "docker" : tab.connId ? "ssh" : "shell";
}

/** A Windows console's default title: the program's path (`C:\Windows\System32\OpenSSH\ssh.EXE`),
 *  maybe after "Administrator: ". */
function isProgramPath(title: string): boolean {
  return /^(?:[^:\\]+: )?[A-Za-z]:\\[^:]*\.(?:exe|com|bat|cmd)$/i.test(title);
}
