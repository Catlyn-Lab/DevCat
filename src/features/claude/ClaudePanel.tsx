// Sidebar for the AI workspace activity: workspace folder, past sessions (every agent's), file tree.
// The AI connection new chats use is picked in the sidebar header (ProviderPicker).
import clsx from "clsx";
import {
  Copy, FolderGit2, FolderOpen, FolderSearch, GitBranch, History, Plus, RefreshCw, Terminal, X, Server, SquareTerminal,
} from "lucide-react";
import { AiTerminalIcon } from "../../components/ui/AppIcons";
import { useCallback, useEffect, useRef, useState, type MouseEvent } from "react";
import { Group, Panel, Separator, usePanelRef } from "react-resizable-panels";
import { toast } from "sonner";
import { Button, IconButton, Spin } from "../../components/ui";
import { api } from "../../lib/api";
import type { AiSession, AiSessions, ClaudeInfo, GitStatus } from "../../lib/types";
import { useContextMenu, type MenuItem } from "../connections/ContextMenu";
import { basename, copyText, relTime, revealPath, REVEAL_LABEL } from "../files/format";
import { openGitRepo } from "../git/open";
import { openClaudeWorkspace } from "./open";
import { pastFolders } from "./history";
import { useSelectedProvider } from "./providers";
import { useAgent } from "../agent/store";
import { AgentJobs } from "../agent/Jobs";
import FileTree, { type FileTreeHandle } from "./sidebar/FileTree";
import { FolderButton, SectionHeader, under, useVisibleInterval } from "./sidebar/parts";
import { SessionsList } from "./sidebar/SessionsList";
import { pickFolder, useWorkspace } from "./sidebar/workspace";
import { RemoteFolderDialog, openRemoteFolderDialog } from "./sidebar/RemoteFolderDialog";
import { openTerminal } from "../terminal/open";
import { displayPath, isRemote, remoteParts } from "../../lib/remotePath";
import { useConnections } from "../../store/connections";
import { folderKey, inProjectFolder, useFolderProjects } from "../../store/folderProjects";

const REFRESH_MS = 15_000;
const INSTALL_CMD = "curl -fsSL https://claude.ai/install.sh | bash";

/** Shorten a path for display: /Users/me/x → ~/x, ssh://devbox/home/me/x → devbox: ~/x */
const tildify = displayPath;

export default function ClaudePanel() {
  const cwd = useWorkspace((s) => s.cwd);
  const [info, setInfo] = useState<ClaudeInfo | null>(null);
  const isClaude = useSelectedProvider().kind === "claude";

  useEffect(() => {
    if (isClaude) api.claudeInfo().then(setInfo).catch(() => setInfo(null));
  }, [isClaude]);

  return (
    <div className="flex h-full flex-col">
      <WorkspaceHeader />
      {isClaude && info && !info.path && <InstallBanner />}
      {cwd ? <Workspace key={cwd} cwd={cwd} /> : <NoFolder />}
    </div>
  );
}

function InstallBanner() {
  return (
    <div className="mx-2 mt-2 rounded-md border border-warn/30 bg-warn/10 p-2 text-[12px]">
      <div className="flex items-center gap-1.5 font-medium text-warn"><Terminal className="size-3.5" /> Claude Code CLI not found</div>
      <div className="mt-1 text-muted">Install it, then restart DevCat:</div>
      <button
        className="selectable mt-1 flex w-full items-center gap-1 rounded bg-app px-1.5 py-1 text-left font-mono text-[11px] text-fg/90 hover:bg-hover"
        title="Copy command"
        onClick={() => void copyText(INSTALL_CMD, "Install command copied")}
      >
        <span className="min-w-0 flex-1 truncate">{INSTALL_CMD}</span>
        <Copy className="size-3 shrink-0 text-faint" />
      </button>
    </div>
  );
}

function NoFolder() {
  const provider = useSelectedProvider();
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
      <AiTerminalIcon className="size-8 text-accent/70" />
      <div className="font-medium text-fg/85">No folder open</div>
      <div className="max-w-56 text-xs text-muted">
        Pick a project folder to chat with {provider.name} about it{provider.kind === "claude" ? ", browse its files and resume past sessions" : ", browse its files and resume past sessions"}.
      </div>
      <Button data-tour="new-chat" variant="primary" onClick={() => void pickFolder()}><FolderOpen className="size-3.5" /> Open folder…</Button>
      <Button variant="ghost" onClick={openRemoteFolderDialog}><Server className="size-3.5" /> Folder on SSH host…</Button>
    </div>
  );
}

/** Current folder + picker menu (open…, recents, folders with past sessions). */
function WorkspaceHeader() {
  const cwd = useWorkspace((s) => s.cwd);
  const recent = useWorkspace((s) => s.recent);
  const setCwd = useWorkspace((s) => s.setCwd);
  const forgetRecent = useWorkspace((s) => s.forgetRecent);
  const branch = useGitBranch(cwd);
  const gitRoot = useSharedGit(cwd)?.root ?? null;
  const provider = useSelectedProvider();
  const isClaude = provider.kind === "claude";
  const menu = useContextMenu();

  const showMenu = async (e: MouseEvent) => {
    const at = under(e);
    // one agent's unreadable history doesn't hide the others' folders, and a slow one (a network folder
    // that doesn't answer) doesn't hold the menu
    const soon = <T,>(p: Promise<T>) => Promise.race([p, new Promise<never>((_, no) => setTimeout(no, 1500))]);
    const [claude, others] = await Promise.allSettled([soon(api.claudeProjects()), soon(api.aiFolders())]);
    const failed = claude.status === "rejected" || others.status === "rejected";
    const past = pastFolders(claude.status === "fulfilled" ? claude.value : [], others.status === "fulfilled" ? others.value : [], folderKey)
      .slice(0, 20)
      .map((p): MenuItem => ({
        label: `${tildify(p.cwd)}${p.claude ? `  ·  ${p.claude} Claude Code session${p.claude === 1 ? "" : "s"}` : ""}${p.lastActive ? `  ·  ${relTime(p.lastActive)}` : ""}`,
        icon: <History className="size-3.5" />,
        onClick: () => setCwd(p.cwd),
      }));
    const items: MenuItem[] = [
      { label: "Open folder…", icon: <FolderOpen className="size-3.5" />, onClick: () => void pickFolder() },
      { label: "Open folder on SSH host…", icon: <Server className="size-3.5" />, onClick: openRemoteFolderDialog },
      { label: "Folders with past sessions", icon: <History className="size-3.5" />, submenu: past.length ? past : [{ label: failed ? "Unavailable" : "None found", disabled: true, onClick: () => {} }] },
    ];
    const recents = recent.filter((r) => r !== cwd);
    // in focus, the project's folders; the others (picking one makes it the project's) under a submenu
    const focus = useConnections.getState().focusProjectId;
    const mine = focus ? recents.filter((r) => inProjectFolder(r, focus)) : recents;
    const elsewhere = recents.filter((r) => !mine.includes(r));
    const folderItem = (r: string): MenuItem => ({ label: tildify(r), icon: isRemote(r) ? <Server className="size-3.5" /> : <FolderOpen className="size-3.5" />, onClick: () => setCwd(r) });
    if (recents.length) {
      items.push("separator");
      items.push(...mine.map(folderItem));
      if (elsewhere.length) items.push({ label: "Other folders", icon: <FolderOpen className="size-3.5" />, submenu: elsewhere.map(folderItem) });
      items.push({ label: "Clear recent folders", icon: <X className="size-3.5" />, onClick: () => recents.forEach(forgetRecent) });
    }
    if (cwd) {
      items.push(
        "separator",
        ...(branch && gitRoot ? [{ label: "Open Git repository", icon: <FolderGit2 className="size-3.5" />, onClick: () => openGitRepo(gitRoot) }] : []),
        { label: "Copy folder path", icon: <Copy className="size-3.5" />, onClick: () => void copyText(remoteParts(cwd)?.path ?? cwd) },
        ...(isRemote(cwd) ? [] : [{ label: REVEAL_LABEL, icon: <FolderSearch className="size-3.5" />, onClick: () => void revealPath(cwd) } as MenuItem]),
        { label: "Close folder", icon: <X className="size-3.5" />, onClick: () => setCwd(null) },
      );
      // the folder stops being the focused project's: its tabs hide, and it's closed here
      const fp = useFolderProjects.getState();
      if (focus && fp.folders[folderKey(cwd)]?.includes(focus)) {
        items.push({ label: "Remove from this project", icon: <X className="size-3.5" />, onClick: () => { fp.remove(cwd, focus); setCwd(null); } });
      }
    }
    menu.show(at, items);
  };

  return (
    <div className="shrink-0 border-b border-line px-2 py-1.5">
      <FolderButton
        icon={isRemote(cwd) ? <Server className="size-4 shrink-0 text-accent" /> : <FolderOpen className={clsx("size-4 shrink-0", cwd ? "text-accent" : "text-faint")} />}
        name={cwd ? basename(cwd) : null}
        path={cwd && tildify(cwd)}
        title={cwd ?? "Open a folder"}
        onClick={(e) => void showMenu(e)}
      >
        {branch && (
          <span className="inline-flex max-w-[45%] shrink-0 items-center gap-0.5 rounded bg-hover px-1.5 py-px font-mono text-[11px] text-muted" title={`Branch ${branch}`}>
            <GitBranch className="size-3 shrink-0" /><span className="truncate">{branch}</span>
          </span>
        )}
      </FolderButton>
      {cwd && (
        <div className="mt-1.5 flex gap-1.5">
          <Button data-tour="new-chat" variant="primary" className="min-w-0 flex-1 justify-center" onClick={() => openClaudeWorkspace(cwd)}>
            <Plus className="size-3.5" /> New {isClaude ? "" : `${provider.name} `}chat
          </Button>
          <Button className="shrink-0" title="Open a terminal in this folder, in its own tab" onClick={() => openTerminal(cwd)}>
            <SquareTerminal className="size-3.5" /> Terminal
          </Button>
        </div>
      )}
      {menu.element}
      <RemoteFolderDialog />
    </div>
  );
}

/** Branch name for the header — read from the shared git status store below. */
function useGitBranch(cwd: string | null) {
  const git = useSharedGit(cwd);
  return git?.isRepo ? (git.branch ?? "detached") : null;
}

// Git status is needed by both the header (branch) and the tree (coloring); keep a tiny shared cache.
const gitListeners = new Set<() => void>();
let gitCache: { cwd: string; status: GitStatus | null } | null = null;
async function refreshGit(cwd: string) {
  try {
    const status = await api.gitStatus(cwd);
    gitCache = { cwd, status };
  } catch {
    gitCache = { cwd, status: null };
  }
  gitListeners.forEach((l) => l());
}
function useSharedGit(cwd: string | null): GitStatus | null {
  const [, force] = useState(0);
  useEffect(() => {
    const l = () => force((n) => n + 1);
    gitListeners.add(l);
    return () => void gitListeners.delete(l);
  }, []);
  useEffect(() => {
    if (cwd && gitCache?.cwd !== cwd) void refreshGit(cwd);
  }, [cwd]);
  return cwd && gitCache?.cwd === cwd ? gitCache.status : null;
}

/** The height of the sessions list over the file tree, as the user left it. */
const SESSIONS_SIZE_KEY = "devcat.claude.sessionsSize";

function Workspace({ cwd }: { cwd: string }) {
  const sessionsOpen = useWorkspace((s) => s.sessionsOpen);
  const setSessionsOpen = useWorkspace((s) => s.setSessionsOpen);
  const git = useSharedGit(cwd);
  const selected = useSelectedProvider();
  const isAgent = selected.kind === "agent";
  const [sessions, setSessions] = useState<AiSession[] | null>(null);
  const [notes, setNotes] = useState<AiSessions["notes"]>([]);
  const chosenKind = useWorkspace((s) => s.sessionKind);
  const sessionKind = chosenKind === undefined ? selected.kind : chosenKind;
  const setSessionKind = useWorkspace((s) => s.setSessionKind);
  const [sessErr, setSessErr] = useState<string | null>(null);
  const [sessLoading, setSessLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [now, setNow] = useState(Date.now());
  const [filesOpen, setFilesOpen] = useState(true);
  const tree = useRef<FileTreeHandle>(null);
  const sessPanel = usePanelRef();
  const filesPanel = usePanelRef();

  const loadSessions = useCallback(async (manual = false) => {
    setSessLoading(true);
    try {
      const l = await api.aiSessions(cwd);
      setSessions(l.sessions);
      setNotes(l.notes);
      setSessErr(null);
    } catch (e) {
      setSessErr(String(e));
      if (manual) toast.error(`Couldn't load sessions: ${String(e)}`);
    } finally {
      setSessLoading(false);
      setNow(Date.now());
    }
  }, [cwd]);

  // again when a DevCat Agent chat finishes a turn (a new or renamed one)
  const agentBusy = useAgent((s) => Object.values(s.chats).some((c) => c.busy));
  useEffect(() => { void loadSessions(); }, [loadSessions, agentBusy]);
  useVisibleInterval(() => {
    void loadSessions();
    void refreshGit(cwd);
    tree.current?.refresh();
  }, REFRESH_MS);

  const toggleSessions = () => {
    const p = sessPanel.current;
    if (!p) return;
    if (p.isCollapsed()) p.expand(); else p.collapse();
  };
  const toggleFiles = () => {
    const p = filesPanel.current;
    if (!p) return;
    if (p.isCollapsed()) p.expand(); else p.collapse();
  };

  // Restore the persisted collapsed state once panels exist.
  useEffect(() => {
    if (!sessionsOpen) sessPanel.current?.collapse();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <Group orientation="vertical" className="min-h-0 flex-1">
      <Panel
        panelRef={sessPanel}
        defaultSize={localStorage.getItem(SESSIONS_SIZE_KEY) ?? "60%"}
        minSize="90px"
        collapsible
        collapsedSize="28px"
        onResize={(size) => {
          const open = !(sessPanel.current?.isCollapsed() ?? false);
          if (open !== sessionsOpen) setSessionsOpen(open);
          // not the size a collapsed Files panel leaves: Files would reopen as a sliver
          if (open && !filesPanel.current?.isCollapsed()) localStorage.setItem(SESSIONS_SIZE_KEY, `${size.asPercentage.toFixed(1)}%`);
        }}
      >
        <div className="flex h-full flex-col">
          <SectionHeader title="Sessions" open={sessionsOpen} onToggle={toggleSessions} count={sessions?.filter((s) => !sessionKind || s.kind === sessionKind).length}>
            <IconButton title="Refresh sessions" className="size-5.5" onClick={() => { void loadSessions(true); void refreshGit(cwd); }}>
              <Spin icon={RefreshCw} spinning={sessLoading} className="size-3.5" />
            </IconButton>
          </SectionHeader>
          {sessionsOpen && isAgent && <AgentJobs cwd={cwd} providerId={selected.id} />}
          {sessionsOpen && (
            <div className="min-h-0 flex-1">
              <SessionsList cwd={cwd} sessions={sessions} notes={notes} error={sessErr} loading={sessLoading} query={query} setQuery={setQuery} kind={sessionKind} setKind={setSessionKind} now={now}
                onRenamed={(r, title) => setSessions((l) => l && l.map((x) => (x.id === r.id && x.kind === r.kind ? { ...x, title } : x)))} />
            </div>
          )}
        </div>
      </Panel>
      <Separator className="h-px bg-line hover:bg-accent data-[separator=active]:bg-accent" />
      <Panel
        panelRef={filesPanel}
        minSize="80px"
        collapsible
        collapsedSize="28px"
        onResize={() => setFilesOpen(!(filesPanel.current?.isCollapsed() ?? false))}
      >
        <div className="flex h-full flex-col">
          <SectionHeader title="Files" open={filesOpen} onToggle={toggleFiles} />
          <div className={clsx("min-h-0 flex-1", !filesOpen && "hidden")}>
            <FileTree ref={tree} cwd={cwd} git={git} />
          </div>
        </div>
      </Panel>
    </Group>
  );
}
