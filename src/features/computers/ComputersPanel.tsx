// Sidebar → Computers: other computers' DevCat this one drives. Pair one with its link (DevCat →
// Mobile → Copy link there), then continue its Claude Code sessions, start new ones and open terminals
// on it as tabs here (ComputerWorkspace.tsx).
import clsx from "clsx";
import { ChevronRight, DatabaseBackup, FolderSearch, Monitor, MoreHorizontal, Plus } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button, Dialog, Input } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { useContextMenu } from "../connections/ContextMenu";
import { callError, computersApi, type Computer } from "./api";
import { computerForgotten } from "../terminal/ptyBackend";
import { openCopyConnections } from "./ConnectionsDialog";
import { ComputerWorkspace } from "./ComputerWorkspace";
import { shownState, useComputers, type Shown } from "./store";
import { useRemoteWorkspaces } from "./workspaces";

const DOT: Record<Shown, string> = {
  online: "bg-ok",
  connecting: "animate-pulse bg-warn",
  offline: "bg-faint",
  removed: "bg-danger",
};

export default function ComputersPanel() {
  const { computers, conn, loaded } = useComputers();
  const menu = useContextMenu();
  const [renaming, setRenaming] = useState<Computer | null>(null);
  const [forgetting, setForgetting] = useState<Computer | null>(null);
  const store = useComputers.getState();
  // one computer's folder and sessions show at a time; the first one until the user picks
  const picked = useRemoteWorkspaces((s) => s.open);
  const setOpen = useRemoteWorkspaces((s) => s.setOpen);
  const open = picked === null ? null : computers.some((c) => c.id === picked) ? picked : computers[0]?.id;

  const rowMenu = (e: React.MouseEvent, c: Computer) => {
    const full = c.access !== "readonly";
    menu.show(e, [
      ...(full ? [{ label: "Browse folders…", icon: <FolderSearch className="size-3.5" />, onClick: () => { setOpen(c.id); useComputers.setState({ browsing: c }); } }, { label: "Copy connections from here…", icon: <DatabaseBackup className="size-3.5" />, onClick: () => openCopyConnections(c) }, "separator" as const] : []),
      { label: "Rename…", onClick: () => setRenaming(c) },
      { label: "Pair again…", onClick: () => useComputers.setState({ adding: { again: c } }) },
      "separator",
      { label: "Forget…", danger: true, onClick: () => setForgetting(c) },
    ]);
  };

  return (
    <div className="flex h-full flex-col overflow-y-auto text-[13px]">
      {loaded && computers.length === 0 && (
        <div className="space-y-2 p-3 text-[12px] text-muted">
          <p>Continue Claude Code sessions, start new ones and run terminals on another computer of yours, as tabs here.</p>
          <p>On that computer: DevCat → Mobile → turn remote access on, <b>New code</b>, <b>Copy link</b>. Then add it here.</p>
          <Button variant="primary" size="sm" onClick={() => useComputers.setState({ adding: {} })}><Plus className="size-3.5" />Add a computer</Button>
        </div>
      )}
      {computers.map((c) => {
        const info = conn[c.id];
        const state = shownState(c, info);
        const label = state === "removed" ? `Removed by ${c.hostName}` : state === "online" ? "online" : state === "connecting" ? "connecting…" : "offline";
        const isOpen = open === c.id;
        // one line for the others, so the open one's sessions have room in a small window
        const readonly = c.access === "readonly" ? " · read-only" : "";
        const says = `${label}${c.os ? ` · ${c.os}` : ""}${readonly}`;
        return (
          <div key={c.id} className={clsx("flex flex-col border-b border-line", isOpen && state === "online" ? clsx("flex-1", c.access === "readonly" ? "min-h-80" : "min-h-104") : "shrink-0")}>
            <div className="group flex shrink-0 cursor-default items-center gap-2 px-3 py-1.5 hover:bg-hover/50" onClick={() => setOpen(isOpen ? null : c.id)} onContextMenu={(e) => rowMenu(e, c)}>
              <span className={clsx("size-2 shrink-0 rounded-full", DOT[state])} title={label} />
              <Monitor className="size-3.5 shrink-0 text-muted" />
              <span className={clsx("min-w-0 flex-1", !isOpen && "flex items-baseline gap-2")}>
                <span className={clsx("truncate font-medium", isOpen ? "block" : "min-w-0")} title={c.hostName !== c.name ? c.hostName : undefined}>{c.name}</span>
                <span className={clsx("truncate text-[11px] text-muted", isOpen ? "block" : "min-w-0 shrink-[2]")} title={says}>{isOpen ? says : label + readonly}</span>
              </span>
              <button className="rounded p-0.5 text-muted opacity-0 group-hover:opacity-100 hover:text-fg focus-visible:opacity-100" title="More" aria-label="More" onClick={(e) => rowMenu(e, c)}>
                <MoreHorizontal className="size-4" />
              </button>
              <button className="rounded p-0.5 text-faint hover:text-fg" aria-expanded={isOpen} aria-label={isOpen ? `Hide ${c.name}` : `Show ${c.name}`} onClick={(e) => { e.stopPropagation(); setOpen(isOpen ? null : c.id); }}>
                <ChevronRight className={clsx("size-3.5 transition-transform duration-100", isOpen && "rotate-90")} />
              </button>
            </div>
            {info?.error && state !== "online" && <div className="px-3 pb-1.5 pl-8 text-[11px] text-danger">{info.error}</div>}
            {isOpen && (state === "online" ? <ComputerWorkspace key={c.id} c={c} /> : (
              <div className="flex items-center gap-2 px-3 pb-2 pl-8 text-[12px] text-muted">
                {state === "removed" ? <Button size="sm" onClick={() => useComputers.setState({ adding: { again: c } })}>Pair again</Button>
                  : <><Button size="sm" loading={state === "connecting"} onClick={() => void computersApi.connect(c.id).catch(() => {})}>Connect</Button><span>Its folders and sessions show when it is connected.</span></>}
              </div>
            ))}
          </div>
        );
      })}
      {computers.length > 0 && (
        <div className="shrink-0 p-2">
          <Button size="sm" variant="ghost" onClick={() => useComputers.setState({ adding: {} })}><Plus className="size-3.5" />Add a computer</Button>
        </div>
      )}
      {menu.element}
      {renaming && <RenameDialog c={renaming} onClose={() => setRenaming(null)} />}
      {forgetting && (
        <Dialog open onClose={() => setForgetting(null)} title={`Forget ${forgetting.name}?`} width={440}
          footer={<><Button variant="ghost" onClick={() => setForgetting(null)}>Cancel</Button><Button variant="danger" onClick={() => {
            const c = forgetting;
            setForgetting(null);
            computersApi.forget(c.id).then((l) => { store.set(l); computerForgotten(c.id); useRemoteWorkspaces.getState().forget(c.id); }).catch((e) => toast.error(errMsg(e)));
          }}>Forget</Button></>}>
          <p className="text-[13px]">This only deletes this computer's side. {forgetting.hostName} still lists it: also remove it there, under DevCat → Mobile → Paired devices → Revoke. Terminals already open on it keep running there.</p>
        </Dialog>
      )}
    </div>
  );
}

function RenameDialog({ c, onClose }: { c: Computer; onClose: () => void }) {
  const [name, setName] = useState(c.name);
  const save = () => {
    computersApi.rename(c.id, name).then((l) => { useComputers.getState().set(l); onClose(); }).catch((e) => toast.error(errMsg(e)));
  };
  return (
    <Dialog open onClose={onClose} title="Rename computer" width={380}
      footer={<><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" onClick={save}>Save</Button></>}>
      <Input autoFocus value={name} maxLength={60} placeholder={c.hostName} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter") save(); }} />
      <p className="mt-1.5 text-[11px] text-faint">Only shown here. Empty: the name the computer reports ({c.hostName}).</p>
    </Dialog>
  );
}

/** "Add a computer": paste the link from DevCat → Mobile → Copy link on the other computer. */
export function AddComputerDialog() {
  const adding = useComputers((s) => s.adding);
  const stage = useComputers((s) => s.pairStage);
  const [link, setLink] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!adding) return null;
  const close = () => { if (!busy) { useComputers.setState({ adding: null, pairStage: null }); setLink(""); setError(null); } };
  const pair = async () => {
    setBusy(true);
    setError(null);
    try {
      const c = await computersApi.pair(link.trim());
      await useComputers.getState().load();
      toast.success(`${c.name} is paired`, { description: c.access === "readonly" ? "Read-only: terminals there can be watched, not opened or typed into." : "Full access" });
      setBusy(false);
      useComputers.setState({ adding: null, pairStage: null });
      setLink("");
    } catch (e) {
      setBusy(false);
      setError(callError(e) || errMsg(e));
    }
  };
  return (
    <Dialog open onClose={close} title={adding.again ? `Pair ${adding.again.name} again` : "Add a computer"} width={500}
      footer={<><Button variant="ghost" disabled={busy} onClick={close}>Cancel</Button><Button variant="primary" loading={busy} disabled={!link.trim()} onClick={() => void pair()}>Pair</Button></>}>
      <div className="space-y-3 text-[13px]">
        <p className="text-[12px] text-muted">
          On the other computer open DevCat → Mobile, turn remote access on, click <b>New code</b>, then <b>Copy link</b>, and paste it here. That computer asks "Allow …?" with Full or Read-only access: this computer can start any program there and type into its terminals, so pair it <b>Full</b>.
        </p>
        <Input autoFocus value={link} placeholder="devcat://pair?…" className="font-mono" disabled={busy} onChange={(e) => setLink(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && link.trim() && !busy) void pair(); }} />
        {busy && <div className="text-[12px] text-muted">{stage?.stage === "waiting" ? `Waiting for someone to click Allow on ${stage.hostName ?? "the other computer"}…` : "Connecting…"}</div>}
        {error && <div className="text-[12px] text-danger">{error}</div>}
        <p className="text-[11px] text-faint">The other computer must stay reachable: DevCat → Mobile → "Stay reachable when the screen is off" keeps it awake while computers are paired. Same Tailscale network, same Wi-Fi, or through the relay.</p>
      </div>
    </Dialog>
  );
}
