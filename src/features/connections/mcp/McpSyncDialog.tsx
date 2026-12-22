// Sync MCP: puts DevCat's MCP server (`devcat mcp`) into Claude Code, Codex, Cursor, Gemini, Command Code
// and OpenCode, so they use the user's connections without any setup. The dialog previews what changes
// in each agent's config (DevCat's own entry is added or replaced, never duplicated) and offers to
// replace other MCP servers that reach the same databases. DevCat writes only into ticked agents: one
// found after the last sync is listed unticked. Each agent can be switched off (DevCat's
// entry is removed and stays out), and "Remove from all agents" takes it back out everywhere.
// Also here: "Pause AI access", and the config to paste into an agent DevCat doesn't write.
// Mounted once by ConnectionDialog.
import { Cable, Copy } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { Badge, Button, Checkbox, Dialog, ErrorBox, Select, Spinner } from "../../../components/ui";
import { api, errMsg } from "../../../lib/api";
import type { McpSyncPlan } from "../../../lib/types";
import { useConnections } from "../../../store/connections";
import { confirmDialog } from "../dialogs";
import { AGENTS } from "./agents";
import { openMcpActivity } from "./McpActivityDialog";

const useMcpSync = create<{ open: boolean }>(() => ({ open: false }));

export const openMcpSync = () => useMcpSync.setState({ open: true });

const ACTION: Record<McpSyncPlan["changes"][number]["action"], { label: string; tone: "ok" | "info" | "warn" | "default" }> = {
  add: { label: "Add", tone: "ok" },
  update: { label: "Replace", tone: "info" },
  remove: { label: "Remove", tone: "warn" },
  unchanged: { label: "Up to date", tone: "default" },
};

/** "2 added, 1 replaced" for the toast. */
function summary(plan: McpSyncPlan, replaced: number): string {
  const n = (a: string) => plan.changes.filter((c) => c.action === a).length;
  const parts = [
    n("add") && `${n("add")} added`,
    n("update") && `${n("update")} replaced`,
    n("remove") && `${n("remove")} removed`,
    replaced && `${replaced} other server${replaced === 1 ? "" : "s"} replaced`,
  ].filter(Boolean);
  return parts.length ? parts.join(", ") : "already up to date";
}

export function McpSyncDialog() {
  const open = useMcpSync((s) => s.open);
  return open ? <SyncView onClose={() => useMcpSync.setState({ open: false })} /> : null;
}

function SyncView({ onClose }: { onClose: () => void }) {
  const [plan, setPlan] = useState<McpSyncPlan | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [replace, setReplace] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const projects = useConnections((s) => s.projects);
  const noFolders = projects.length > 0 && projects.every((p) => !p.folders?.length && !p.remotes?.length);
  // DevCat has an entry somewhere: something to take out again
  const synced = !!plan?.changes.some((c) => c.action !== "add");

  // only the newest preview's reply counts: an older one would bring back the switches of then
  const asked = useRef(0);
  /** Show what syncing with this choice would change; `notes`: what just happened. */
  const preview = async (off?: string[], accept?: string[], notes?: string[]) => {
    const seq = ++asked.current;
    try {
      const next = await api.mcpSyncPreview(off, accept);
      if (seq !== asked.current) return;
      setPlan(notes ? { ...next, notes } : next);
      setError(null);
    } catch (e) {
      if (seq === asked.current) setError(errMsg(e));
    }
  };

  const [paused, setPaused] = useState(false);
  useEffect(() => {
    void preview();
    void api.mcpPaused().then(setPaused, () => {});
  }, []);

  /** Pause or resume every agent's use of DevCat, at once (no Sync needed). */
  const pause = async (on: boolean) => {
    try {
      await api.mcpSetPaused(on);
      setPaused(on);
    } catch (e) {
      setError(errMsg(e));
    }
  };

  // the agents offered when the dialog opened: unticking one again only leaves it alone, while
  // unticking one that has DevCat's server takes that out
  const news = useRef<string[] | null>(null);
  if (plan && !news.current) news.current = plan.offered;
  const ticked = (p: McpSyncPlan) => p.agents.filter((a) => !p.off.includes(a) && !p.offered.includes(a));

  /** Switch an agent on or off: preview what that changes (saved by Sync). */
  const toggle = (agent: string, on: boolean) => {
    if (!plan) return;
    const without = (l: string[]) => l.filter((a) => a !== agent);
    const isNew = !!news.current?.includes(agent);
    const next = {
      ...plan,
      off: on || isNew ? without(plan.off) : [...plan.off, agent],
      offered: !on && isNew ? [...plan.offered, agent] : without(plan.offered),
    };
    setPlan(next);
    setReplace(new Set());
    void preview(next.off, ticked(next));
  };

  const removeAll = async () => {
    const ok = await confirmDialog({
      title: "Remove DevCat from all agents?",
      message: "DevCat's MCP server is removed from every agent's config, and DevCat stops keeping them up to date. Your other MCP servers stay. Sync adds it again.",
      confirmLabel: "Remove",
      danger: true,
    });
    if (!ok) return;
    setBusy(true);
    try {
      const done = await api.mcpSyncRemove();
      // a note: some agent still has it (its config couldn't be changed), so the dialog stays
      if (done.notes.length) {
        toast.warning("DevCat's MCP server wasn't removed everywhere: see the notes");
        await preview(undefined, undefined, done.notes);
        return;
      }
      toast.success("DevCat's MCP server was removed from your agents");
      onClose();
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const apply = async () => {
    if (!plan) return;
    setBusy(true);
    try {
      const done = await api.mcpSyncApply([...replace], plan.off, ticked(plan));
      if (done.notes.length) {
        toast.warning(`MCP synced: ${summary(done, 0)}. See the notes for what was left.`);
        setReplace(new Set());
        news.current = done.offered;
        await preview(undefined, undefined, done.notes);
        return;
      }
      toast.success(`MCP synced: ${summary(done, replace.size)}`, {
        description: "Start a new agent session to pick it up. DevCat keeps it up to date as your projects change.",
      });
      onClose();
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const tick = (id: string, on: boolean) => setReplace((s) => {
    const next = new Set(s);
    if (on) next.add(id); else next.delete(id);
    return next;
  });

  return (
    <Dialog
      open
      title={<span className="flex items-center gap-2"><Cable className="size-4" />Sync MCP</span>}
      width={720}
      onClose={onClose}
      footer={
        <>
          <Button onClick={() => { onClose(); openMcpActivity(); }}>Activity…</Button>
          <Button className="mr-auto" disabled={!synced || busy} onClick={() => void removeAll()}>Remove from all agents</Button>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} disabled={!plan || !plan.agents.length} onClick={() => void apply()}>Sync</Button>
        </>
      }
    >
      <div className="flex flex-col gap-4 text-[13px]">
        <p className="text-fg/90">
          Adds DevCat's MCP server to your coding agents, so they can read schemas and run queries on your connections
          without any setup. In a project's code folder an agent gets that project's connections plus the shared ones;
          anywhere else, only the shared ones. Passwords stay in DevCat. Each connection's AI / MCP access (Edit connection →
          Advanced) says whether agents see it, only read, or may change data; new connections start read-only.
          After a sync, DevCat puts its entry back in the ticked agents if a config loses or changes it. An agent you install later
          is offered here first.
        </p>
        <div className="flex flex-col gap-0.5">
          <Checkbox label="Pause AI access" checked={paused} onChange={(v) => void pause(v)} />
          <span className={paused ? "pl-5 text-xs text-warn" : "pl-5 text-xs text-muted"}>
            {paused ? "Paused: every DevCat tool an agent calls is refused until you untick this." : "Refuses every DevCat tool agents call, until you turn it off."}
          </span>
          <span className="pl-5 text-xs text-muted">
            Agents that already ran when DevCat was updated still use the old version, which doesn't know this pause or “Ask me before an
            agent changes data”: restart them once.
          </span>
        </div>
        {error && <ErrorBox error={error} />}
        {!plan && !error && <div className="flex justify-center py-6"><Spinner /></div>}
        {plan && (
          <>
            {plan.agents.length > 0 && (
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5">
                <span className="text-xs text-muted" title="Untick an agent to take DevCat's server out of it and keep it out">Found:</span>
                {plan.agents.map((a) => <Checkbox key={a} label={a} checked={!plan.off.includes(a) && !plan.offered.includes(a)} onChange={(on) => toggle(a, on)} />)}
              </div>
            )}
            {plan.offered.length > 0 && (
              <div className="text-xs text-muted">New here: {plan.offered.join(", ")}. DevCat leaves {plan.offered.length === 1 ? "it" : "them"} alone until you tick {plan.offered.length === 1 ? "it" : "them"} and sync.</div>
            )}
            {plan.changes.length > 0 && (
              <table className="w-full text-left text-xs">
                <thead className="text-muted">
                  <tr><th className="pb-1 font-normal">Agent</th><th className="pb-1 font-normal">For</th><th className="pb-1 font-normal">File</th><th /></tr>
                </thead>
                <tbody>
                  {plan.changes.map((c, i) => (
                    <tr key={i} className="border-t border-line/60">
                      <td className="py-1.5 pr-3 whitespace-nowrap">{c.agent}</td>
                      <td className="selectable py-1.5 pr-3 break-all">{c.scope}</td>
                      <td className="selectable py-1.5 pr-3 font-mono text-[11px] text-muted break-all">{c.file}</td>
                      <td className="py-1.5 text-right"><Badge tone={ACTION[c.action].tone}>{ACTION[c.action].label}</Badge></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            {plan.lookalikes.length > 0 && (
              <div className="flex flex-col gap-2">
                <div className="font-medium">Other MCP servers for your connections</div>
                <div className="text-xs text-muted">
                  These servers reach a database DevCat already has. Tick the ones DevCat should replace: they're removed from that config,
                  and the agent uses DevCat's server instead. Unticked ones are left as they are.
                </div>
                {plan.lookalikes.map((l) => (
                  <div key={l.id} className="flex flex-col gap-0.5">
                    <Checkbox
                      label={`Replace "${l.server}" (${l.agent}, ${l.scope}): reaches ${l.connection}`}
                      checked={replace.has(l.id)}
                      onChange={(on) => tick(l.id, on)}
                    />
                    <span className="selectable pl-5 font-mono text-[11px] text-faint break-all">{l.file}</span>
                  </div>
                ))}
              </div>
            )}
            {plan.notes.map((n) => <div key={n} className="rounded-md border border-warn/30 bg-warn/10 p-2 text-xs">{n}</div>)}
            <CopyConfig />
            {noFolders && (
              <div className="text-xs text-muted">
                Tip: give a project its code folders or git remotes (right-click the project → Code folders &amp; MCP…) to keep its connections to that repository.
                Until then every agent gets every connection.
              </div>
            )}
          </>
        )}
      </div>
    </Dialog>
  );
}

/** The entry to paste into an agent's settings by hand. */
function CopyConfig() {
  const [agent, setAgent] = useState("other");
  const copy = async () => {
    try {
      const { file, text } = await api.mcpSyncConfig(agent);
      await navigator.clipboard.writeText(text);
      toast.success("Config copied", { description: `Add it to ${file}.` });
    } catch (e) {
      toast.error(errMsg(e));
    }
  };
  return (
    <div className="flex flex-wrap items-center gap-2 text-xs">
      <span className="text-muted">Set up by hand:</span>
      <Select aria-label="Agent" className="w-56!" value={agent} onChange={(e) => setAgent(e.target.value)}>
        {AGENTS.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
        <option value="vscode">VS Code (user mcp.json)</option>
        <option value="other">Another agent</option>
      </Select>
      <Button size="sm" onClick={() => void copy()}><Copy className="size-3.5" />Copy config</Button>
    </div>
  );
}

let suggested = false;

/** Once: offer to set it up, or to add an agent found since, when there are connections to give them. */
export async function suggestMcpSync() {
  if (suggested) return;
  suggested = true;
  try {
    const plan = await api.mcpSyncPreview();
    const agents = plan.enabled ? plan.offered : plan.agents;
    if (plan.dismissed || !agents.length || !useConnections.getState().connections.length) return;
    toast(`Let ${agents.join(", ")} use your connections?`, {
      description: "Sync MCP adds DevCat's MCP server to them: agents can then read schemas and run queries without setup.",
      duration: Infinity,
      action: { label: "Set up…", onClick: openMcpSync },
      cancel: { label: "Not now", onClick: () => void api.mcpSyncDismiss().catch(() => {}) },
    });
  } catch {
    // older backend or no home folder: nothing to offer
  }
}
