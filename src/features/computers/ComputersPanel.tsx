// Sidebar → Computers: other computers' DevCat this one drives. Pair one with its link (DevCat →
// Mobile → Copy link there), then open a terminal or Claude Code on it as a tab here.
import clsx from "clsx";
import { Monitor, MoreHorizontal, Plus, SquareTerminal, TerminalSquare } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button, Dialog, Input } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { useContextMenu } from "../connections/ContextMenu";
import { callError, computersApi, type Computer } from "./api";
import { computerForgotten } from "../terminal/ptyBackend";
import { shownState, useComputers, type Shown } from "./store";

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

  const rowMenu = (e: React.MouseEvent, c: Computer) => {
    menu.show(e, [
      { label: "New terminal…", icon: <SquareTerminal className="size-3.5" />, onClick: () => useComputers.setState({ newTerminal: c }) },
      { label: "Running terminals…", icon: <TerminalSquare className="size-3.5" />, onClick: () => useComputers.setState({ running: c }) },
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
          <p>Run terminals and Claude Code on another computer of yours, and drive them from here as tabs.</p>
          <p>On that computer: DevCat → Mobile → turn remote access on, <b>New code</b>, <b>Copy link</b>. Then add it here.</p>
          <Button variant="primary" size="sm" onClick={() => useComputers.setState({ adding: {} })}><Plus className="size-3.5" />Add a computer</Button>
        </div>
      )}
      {computers.map((c) => {
        const info = conn[c.id];
        const state = shownState(c, info);
        const label = state === "removed" ? `Removed by ${c.hostName}` : state === "online" ? "online" : state === "connecting" ? "connecting…" : "offline";
        return (
          <div key={c.id} className="group border-b border-line px-3 py-2" onContextMenu={(e) => rowMenu(e, c)}>
            <div className="flex items-center gap-2">
              <span className={clsx("size-2 shrink-0 rounded-full", DOT[state])} title={label} />
              <Monitor className="size-3.5 shrink-0 text-muted" />
              <span className="min-w-0 flex-1 truncate font-medium" title={c.hostName !== c.name ? c.hostName : undefined}>{c.name}</span>
              <button className="rounded p-0.5 text-muted opacity-0 hover:text-fg group-hover:opacity-100" title="More" onClick={(e) => rowMenu(e, c)}>
                <MoreHorizontal className="size-4" />
              </button>
            </div>
            <div className="mt-0.5 flex items-center gap-2 pl-6 text-[11px] text-muted">
              <span className="truncate">{label}{c.os ? ` · ${c.os}` : ""}{c.access === "readonly" ? " · read-only" : ""}</span>
            </div>
            {info?.error && state !== "online" && <div className="mt-0.5 pl-6 text-[11px] text-danger">{info.error}</div>}
            <div className="mt-1.5 flex gap-1.5 pl-6">
              {state === "removed" ? (
                <Button size="sm" onClick={() => useComputers.setState({ adding: { again: c } })}>Pair again</Button>
              ) : (
                <Button size="sm" disabled={c.access === "readonly"} title={c.access === "readonly" ? `${c.hostName} paired this computer as read-only: it can't open or type into terminals. Change it there: DevCat → Mobile → Paired devices.` : state === "offline" ? "It will connect first" : undefined} onClick={() => useComputers.setState({ newTerminal: c })}>
                  <SquareTerminal className="size-3.5" />New terminal…
                </Button>
              )}
              {state !== "removed" && (
                <Button size="sm" title={state === "offline" ? "It will connect first" : "Terminals already running there: open one in a tab here"} onClick={() => useComputers.setState({ running: c })}>
                  <TerminalSquare className="size-3.5" />Running terminals
                </Button>
              )}
            </div>
          </div>
        );
      })}
      {computers.length > 0 && (
        <div className="p-3">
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
            computersApi.forget(c.id).then((l) => { store.set(l); computerForgotten(c.id); }).catch((e) => toast.error(errMsg(e)));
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
