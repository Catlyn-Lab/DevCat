// "Running terminals" on a computer: what its `agents` call lists (its own tabs, phones', this
// computer's), with the folder, the program and who started it. Clicking one opens it in a tab in
// attach mode: the screen so far, then live output. Closing that tab only stops showing it.
import { Monitor, RefreshCw, SquareTerminal } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Button, Dialog, Spinner } from "../../components/ui";
import { openTab } from "../../store/tabs";
import { KINDS } from "../claude/providers";
import { findRemoteTab } from "../terminal/ptyBackend";
import { callError, computersApi } from "./api";
import { programLabel, remoteTabKey, remoteTitle, sortRunning, startedBy, type RunningTerminal } from "./running";
import { useComputers } from "./store";

const REFRESH_MS = 5000;

export default function RunningTerminalsDialog() {
  const c = useComputers((s) => s.running);
  if (!c) return null;
  return <Body key={c.id} />;
}

function Body() {
  const c = useComputers((s) => s.running)!;
  const close = () => useComputers.setState({ running: null });
  const [list, setList] = useState<RunningTerminal[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setBusy(true);
    try {
      const r = await computersApi.call<{ terminals?: RunningTerminal[] }>(c.id, "agents");
      setList(sortRunning(r.terminals ?? []));
      setError(null);
    } catch (e) {
      setError(callError(e));
    } finally {
      setBusy(false);
    }
  }, [c.id]);

  // asked now, then every few seconds while the dialog is open
  useEffect(() => {
    void load();
    const t = setInterval(() => void load(), REFRESH_MS);
    return () => clearInterval(t);
  }, [load]);

  const open = (t: RunningTerminal) => {
    const label = programLabel(t.program, KINDS);
    // already shown here (one this window opened, or attached before): show that tab, not a second one
    const shown = findRemoteTab(c.id, t.id);
    openTab(
      { type: "terminal", cwd: t.cwd, computer: c.id, computerName: c.name, program: t.program, attach: t.id, agentLabel: label },
      remoteTitle(label, t.cwd, c.name),
      shown ?? remoteTabKey(c.id, t.id),
    );
    close();
  };

  return (
    <Dialog open onClose={close} width={620}
      title={<span className="flex items-center gap-2"><Monitor className="size-4" />Running terminals on {c.name}</span>}
      footer={<><Button variant="ghost" onClick={() => void load()} disabled={busy}><RefreshCw className="size-3.5" />Refresh</Button><Button variant="ghost" onClick={close}>Close</Button></>}>
      <div className="space-y-2 text-[13px]">
        {c.access === "readonly" && <div className="rounded-md border border-line bg-raised px-3 py-2 text-[12px] text-warn">{c.hostName} paired this computer as read-only: you can watch these terminals, not type into them.</div>}
        {error && <div className="text-[12px] text-danger">{error}</div>}
        {!list && !error && <div className="flex items-center gap-2 p-3 text-muted"><Spinner className="size-3.5" />Asking {c.name}…</div>}
        {list?.length === 0 && <div className="p-3 text-[12px] text-faint">No terminal is running on {c.name}.</div>}
        <div className="max-h-80 overflow-y-auto rounded-md border border-line bg-app empty:hidden">
          {list?.map((t) => (
            <button key={t.id} className="flex w-full items-center gap-3 border-b border-line px-3 py-2 text-left last:border-b-0 hover:bg-hover" onClick={() => open(t)} title={t.cwd}>
              <SquareTerminal className="size-4 shrink-0 text-muted" />
              <span className="min-w-0 flex-1">
                <span className="block truncate font-medium">{programLabel(t.program, KINDS)}</span>
                <span className="block truncate font-mono text-[11px] text-muted">{t.cwd}</span>
              </span>
              <span className="shrink-0 text-right text-[11px] text-muted">
                <span className="block">{startedBy(t.origin, c.name)}</span>
                <span className="block text-faint">{t.startedAt ? new Date(t.startedAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : ""}</span>
              </span>
            </button>
          ))}
        </div>
        <p className="text-[11px] text-faint">A terminal opens in a tab here: its screen so far, then live output. Closing the tab only stops showing it; the program keeps running on {c.name}.</p>
      </div>
    </Dialog>
  );
}
