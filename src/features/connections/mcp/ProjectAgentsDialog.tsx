// A project's code folders, git remotes, allowed agents and MCP writes. Agents working in the
// folders or an allowed clone of the remotes (DevCat Agent, and Claude Code / Codex / Cursor / Gemini… through
// Sync MCP) get the project's connections; a project with neither shares them with every folder.
// Mounted once by ConnectionDialog.
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { FolderOpen, GitBranch, X } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { Button, Checkbox, Dialog, ErrorBox, IconButton, Input } from "../../../components/ui";
import { api, errMsg } from "../../../lib/api";
import type { Project } from "../../../lib/types";
import { localStart } from "../../../lib/remotePath";
import { useConnections } from "../../../store/connections";
import { AGENTS } from "./agents";
import { answerClone, loadClones, useClones } from "./CloneApproval";
import { openMcpSync } from "./McpSyncDialog";

const useProjectAgents = create<{ project: Project | null }>(() => ({ project: null }));

export const openProjectAgents = (project: Project) => useProjectAgents.setState({ project });

export function ProjectAgentsDialog() {
  const project = useProjectAgents((s) => s.project);
  return project ? <AgentsView key={project.id} project={project} onClose={() => useProjectAgents.setState({ project: null })} /> : null;
}

function AgentsView({ project, onClose }: { project: Project; onClose: () => void }) {
  const [folders, setFolders] = useState<string[]>(project.folders ?? []);
  const [writes, setWrites] = useState(!!project.mcpWrites);
  const [remotes, setRemotes] = useState<string[]>(project.remotes ?? []);
  const [remote, setRemote] = useState("");
  const [some, setSome] = useState(!!project.agents?.length);
  const [agents, setAgents] = useState<string[]>(project.agents ?? []);
  const addRemote = () => {
    const r = remote.trim();
    if (r && !remotes.includes(r)) setRemotes([...remotes, r]);
    setRemote("");
  };
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const add = async () => {
    const dir = await openDialog({ directory: true, multiple: true, defaultPath: folders.find((f) => localStart(f)) });
    const picked = (Array.isArray(dir) ? dir : dir ? [dir] : []).filter((d) => !folders.includes(d));
    if (picked.length) setFolders([...folders, ...picked]);
  };

  const save = async () => {
    if (some && !agents.length) {
      setError("Tick at least one agent, or untick “Only some agents”.");
      return;
    }
    setBusy(true);
    try {
      // a remote typed but not added counts too
      const all = remote.trim() ? [...remotes, remote.trim()] : remotes;
      await useConnections.getState().saveProject({ ...project, folders, mcpWrites: writes, remotes: all, agents: some ? agents : [] });
      // the backend updates synced agents' configs; until the first sync, offer it
      const plan = await api.mcpSyncPreview().catch(() => null);
      if (plan && !plan.enabled && plan.agents.length) {
        toast.success(`Saved ${project.name}`, { action: { label: "Sync MCP…", onClick: openMcpSync } });
      } else {
        toast.success(`Saved ${project.name}`);
      }
      onClose();
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      title={`Code folders & MCP · ${project.name}`}
      width={560}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} onClick={() => void save()}>Save</Button>
        </>
      }
    >
      <div className="flex flex-col gap-4 text-[13px]">
        <p className="text-fg/90">
          Agents working in these folders (Claude Code, Codex, Cursor, Gemini, Command Code and DevCat Agent) get this project's connections,
          plus the connections in no project. Without folders or git remotes, this project's connections are shared with every folder.
        </p>
        <div className="flex flex-col gap-1">
          {folders.length === 0 && <div className="text-xs text-muted">{remotes.length ? "No folders: only allowed clones of the remotes below." : "No folders: shared with every folder."}</div>}
          {folders.map((f) => (
            <div key={f} className="flex items-center gap-2 rounded-md border border-line bg-app px-2 py-1">
              <FolderOpen className="size-3.5 shrink-0 text-muted" />
              <span className="selectable min-w-0 flex-1 truncate font-mono text-xs" title={f}>{f}</span>
              <IconButton title="Remove" onClick={() => setFolders(folders.filter((x) => x !== f))}><X className="size-3.5" /></IconButton>
            </div>
          ))}
          <div><Button size="sm" onClick={() => void add()}><FolderOpen className="size-3.5" />Add folder…</Button></div>
        </div>
        <div className="flex flex-col gap-1">
          <span className="font-medium">Git remotes</span>
          <span className="text-xs text-muted">A clone of one of these repositories (by its remote “origin”) counts as a code folder once you allow it. DevCat asks when an agent first works in one.</span>
          {remotes.map((r) => (
            <div key={r} className="flex items-center gap-2 rounded-md border border-line bg-app px-2 py-1">
              <GitBranch className="size-3.5 shrink-0 text-muted" />
              <span className="selectable min-w-0 flex-1 truncate font-mono text-xs" title={r}>{r}</span>
              <IconButton title="Remove" onClick={() => setRemotes(remotes.filter((x) => x !== r))}><X className="size-3.5" /></IconButton>
            </div>
          ))}
          <div className="flex gap-1.5">
            <Input aria-label="Git remote" placeholder="git@github.com:acme/shop.git" spellCheck={false} value={remote} onChange={(e) => setRemote(e.target.value)}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); addRemote(); } }} />
            <Button size="sm" disabled={!remote.trim()} onClick={addRemote}>Add</Button>
          </div>
          <ClonesOf project={project.id} />
        </div>
        <div className="flex flex-col gap-1">
          <Checkbox label="Only some agents may reach this project" checked={some} onChange={setSome} />
          {some && (
            <div className="flex flex-wrap gap-x-4 gap-y-1.5 pl-5">
              {AGENTS.map(([id, name]) => (
                <Checkbox key={id} label={name} checked={agents.includes(id)} onChange={(on) => setAgents(on ? [...agents, id] : agents.filter((a) => a !== id))} />
              ))}
            </div>
          )}
          <span className="pl-5 text-xs text-muted">
            Over MCP, other agents don't see this project's connections, network profiles or notes. DevCat goes by the name an agent
            gives itself, so this keeps honest agents apart; it doesn't stop a program that pretends to be another.
          </span>
        </div>
        <div className="flex flex-col gap-1">
          <Checkbox label="Allow writes from MCP" checked={writes} onChange={setWrites} />
          <span className="pl-5 text-xs text-muted">
            For this project's older connections that have no AI access of their own: agents connected over MCP may change data
            (INSERT, UPDATE, DELETE, DDL, Redis writes). Off: they only read. Each connection's own setting (Edit connection → Advanced →
            AI / MCP access) wins, and read-only connections stay read-only either way.
          </span>
        </div>
        {error && <ErrorBox error={error} />}
      </div>
    </Dialog>
  );
}

/** The clones agents worked in, with the user's answer; changed at once (no Save needed). */
function ClonesOf({ project }: { project: string }) {
  const clones = useClones();
  useEffect(() => void loadClones(), []);
  const rows = ([["waiting", "Waiting"], ["allowed", "Allowed"], ["refused", "Not allowed"]] as const)
    .flatMap(([key, label]) => clones[key].filter((c) => c.project === project).map((c) => ({ c, key, label })));
  if (!rows.length) return null;
  return (
    <div className="flex flex-col gap-1">
      <span className="text-xs text-muted">Clones on this computer</span>
      {rows.map(({ c, key, label }) => (
        <div key={`${c.remote} ${c.path}`} className="flex items-center gap-2 rounded-md border border-line bg-app px-2 py-1">
          <span className="selectable min-w-0 flex-1 truncate font-mono text-xs" title={`${c.path} (${c.remote})`}>{c.path}</span>
          <span className="shrink-0 text-xs text-muted">{label}</span>
          {key !== "allowed" && <Button size="sm" onClick={() => void answerClone(c, true)}>Allow</Button>}
          {key !== "refused" && <Button size="sm" onClick={() => void answerClone(c, false)}>Don't allow</Button>}
        </div>
      ))}
    </div>
  );
}
