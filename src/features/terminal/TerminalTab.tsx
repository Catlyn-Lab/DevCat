// A terminal tab: a login shell in a folder (local, or on an SSH host / saved SSH session), on its
// own, apart from any agent chat. Closing the tab ends the shell.
import { useEffect, useRef, useState } from "react";
import { useTabVisible, useTabs } from "../../store/tabs";
import type { Tab } from "../../tabs/types";
import { TerminalPane } from "../claude/TerminalPane";
import { QuickBar } from "./QuickBar";
import { forgetRemoteTab, noteRemoteTab } from "./ptyBackend";

type TerminalTabT = Extract<Tab, { type: "terminal" }>;

export default function TerminalTab({ tab }: { tab: TerminalTabT }) {
  // on screen (fitted, drawing) vs where the user is (takes the keyboard): with split panes they differ
  const visible = useTabVisible(tab.id);
  const focused = useTabs((s) => s.activeId === tab.id) && visible;
  const [pty, setPty] = useState<string | null>(null);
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
  // the tab menu's Detach needs to know which terminal on the other computer this tab shows
  useEffect(() => {
    if (!tab.computer) return;
    noteRemoteTab(tab.id, tab.computer, pty);
    return () => forgetRemoteTab(tab.id);
  }, [tab.id, tab.computer, pty]);
  return (
    // no background: the terminal draws on the work area's (Appearance → Terminal)
    <div className="flex h-full flex-col">
      <div className="min-h-0 flex-1">
        <TerminalPane cwd={tab.cwd} program={tab.program ?? null} providerId={tab.providerId} getArgs={tab.args ? async () => tab.args! : undefined} name={paneName(tab)} visible={visible} focus={focused} attachId={tab.attach} computer={tab.computer} computerName={tab.computerName} shiftEnterNewline={!!tab.computer && !!tab.providerId} onPty={setPty} onTitle={onTitle} />
      </div>
      <QuickBar ptyId={pty} cwd={tab.cwd} computer={tab.computer} />
    </div>
  );
}

/** What the exit line calls the program. */
function paneName(tab: TerminalTabT): string {
  if (tab.computer && tab.providerId) return "Claude Code";
  if (tab.attach || tab.computer) return tab.program?.split(/[\\/]/).pop()?.replace(/\.exe$/i, "") || "shell";
  return tab.program ? "docker" : tab.connId ? "ssh" : "shell";
}

/** A Windows console's default title: the program's path (`C:\Windows\System32\OpenSSH\ssh.EXE`),
 *  maybe after "Administrator: ". */
function isProgramPath(title: string): boolean {
  return /^(?:[^:\\]+: )?[A-Za-z]:\\[^:]*\.(?:exe|com|bat|cmd)$/i.test(title);
}
