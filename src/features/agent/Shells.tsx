// The commands a DevCat Agent chat keeps running in the background (`shell` with `background`,
// crates/harness/src/jobs.rs): a chip above the chat box that opens to what each printed.
import { useEffect, useRef, useState } from "react";
import clsx from "clsx";
import { ChevronDown, SquareTerminal, X } from "lucide-react";
import { Button, IconButton, Spinner } from "../../components/ui";
import { api, errMsg } from "../../lib/api";
import type { AgentShell } from "../../lib/types";
import { fmtDuration, shellsLabel } from "./model";
import { useAgent } from "./store";

/** What's kept of an output here: a chatty server's window isn't a log viewer. */
const SHOWN = 200_000;

/** How many of a chat's commands run in the background. */
export const useRunningShells = (tabId: string) => useAgent((s) => s.chats[tabId]?.shells?.filter((x) => x.state === "running").length ?? 0);

export function ShellsBar({ tabId }: { tabId: string }) {
  const shells = useAgent((s) => s.chats[tabId]?.shells);
  const sessionId = useAgent((s) => s.chats[tabId]?.sessionId);
  const [open, setOpen] = useState(false);
  const [picked, setPicked] = useState<string | null>(null);
  const [, tick] = useState(0);
  const running = shells?.some((s) => s.state === "running");
  // the run times, once a second while they show
  useEffect(() => {
    if (!open || !running) return;
    const t = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(t);
  }, [open, running]);
  if (!shells?.length || !sessionId) return null;
  const failed = shells.some((s) => s.state === "ended" && s.code !== 0);
  // the one that was asked about, else the newest that runs
  const shown = shells.find((s) => s.id === picked) ?? shells.filter((s) => s.state === "running").pop() ?? shells[shells.length - 1];
  return (
    <div className={clsx("mb-2", open && "overflow-hidden rounded-xl border border-line bg-panel")}>
      <button type="button" onClick={() => setOpen(!open)} aria-expanded={open} title="Commands the agent keeps running in the background"
        className={clsx("flex items-center gap-1.5 text-[12px] text-muted hover:text-fg", open ? "w-full px-3 py-1.5" : "rounded-full border border-line bg-raised px-3 py-0.5")}>
        <SquareTerminal className={clsx("size-3.5 shrink-0", running ? "text-ok" : failed ? "text-err" : "text-faint")} />
        <span className={clsx(running && "text-fg")}>{shellsLabel(shells)}</span>
        {!open && shells.length === 1 && <span className="max-w-[320px] truncate font-mono text-[11.5px] text-faint">{shells[0].command.split("\n")[0]}</span>}
        <ChevronDown className={clsx("size-3.5 shrink-0 transition-transform", open ? "ml-auto" : "-rotate-90")} />
      </button>
      {open && (
        <div className="border-t border-line">
          <div role="list" className="max-h-[168px] overflow-y-auto p-1">
            {shells.map((s) => <ShellRow key={s.id} shell={s} sessionId={sessionId} picked={s.id === shown.id} onPick={() => setPicked(s.id)} />)}
          </div>
          <ShellOutput key={shown.id} shell={shown} sessionId={sessionId} />
        </div>
      )}
    </div>
  );
}

function ShellRow({ shell, sessionId, picked, onPick }: { shell: AgentShell; sessionId: string; picked: boolean; onPick: () => void }) {
  const [stopping, setStopping] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = shell.state === "running";
  const stop = () => {
    setStopping(true);
    setError(null);
    api.agentShellStop(sessionId, shell.id).catch((e) => setError(errMsg(e))).finally(() => setStopping(false));
  };
  return (
    <div role="listitem" className={clsx("flex items-center gap-2 rounded-md pr-1 pl-2", picked ? "bg-hover" : "hover:bg-hover/60")}>
      <button type="button" onClick={onPick} aria-pressed={picked} title={shell.command} className="flex min-w-0 flex-1 items-center gap-2 py-1.5 text-left">
        <span className={clsx("size-1.5 shrink-0 rounded-full", running ? "bg-ok" : shell.state === "ended" && shell.code !== 0 ? "bg-err" : "bg-faint")} />
        <span className="min-w-0 truncate font-mono text-[12px] text-fg">{shell.command.split("\n")[0]}</span>
        <span className="shrink-0 text-[11px] text-faint" title="What the agent calls it">{shell.id}</span>
        <span className="ml-auto shrink-0 text-[11.5px] text-faint tabular-nums">
          {error ? <span className="text-err">{error}</span>
            : `${running ? "" : shell.state === "stopped" ? "stopped after " : shell.code === null ? "killed after " : `exit code ${shell.code} after `}${fmtDuration(Math.max(0, (shell.endedMs ?? Date.now()) - shell.startedMs))}`}
        </span>
      </button>
      {running
        ? <Button size="sm" variant="ghost" className="shrink-0" disabled={stopping} onClick={stop} title="Stop it, with everything it started">{stopping ? <Spinner className="size-3.5" /> : "Stop"}</Button>
        : <IconButton title="Remove from the list" onClick={stop}><X className="size-3.5" /></IconButton>}
    </div>
  );
}

/** What one printed, read once a second while it runs. */
function ShellOutput({ shell, sessionId }: { shell: AgentShell; sessionId: string }) {
  const [text, setText] = useState("");
  const [cut, setCut] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);
  const next = useRef(0);
  const pre = useRef<HTMLPreElement>(null);
  const atEnd = useRef(true);
  const running = shell.state === "running";
  useEffect(() => {
    let live = true;
    let timer = 0;
    const read = async () => {
      try {
        const p = await api.agentShellOutput(sessionId, shell.id, next.current);
        if (!live) return;
        next.current = p.next;
        if (p.cut) setCut(true);
        if (p.text) setText((t) => {
          const all = t + p.text;
          if (all.length <= SHOWN) return all;
          setCut(true);
          return all.slice(all.indexOf("\n", all.length - SHOWN) + 1);
        });
        setError(null);
      } catch (e) {
        if (live) setError(errMsg(e));
      }
      if (!live) return;
      setLoaded(true);
      if (running) timer = window.setTimeout(() => void read(), 1000);
    };
    void read();
    return () => { live = false; clearTimeout(timer); };
  }, [sessionId, shell.id, running]);
  useEffect(() => { if (atEnd.current && pre.current) pre.current.scrollTop = pre.current.scrollHeight; }, [text]);
  return (
    <pre ref={pre} tabIndex={0} aria-label={`Output of ${shell.command.split("\n")[0]}`} onScroll={(e) => { const p = e.currentTarget; atEnd.current = p.scrollHeight - p.scrollTop - p.clientHeight < 24; }}
      className="h-[180px] overflow-auto border-t border-line bg-app px-3 py-2 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap text-muted">
      {cut && <span className="text-faint">[… the start isn't kept …]{"\n"}</span>}
      {error ? <span className="text-err">{error}</span> : text || <span className="text-faint">{loaded ? "Nothing printed yet" : "Reading…"}</span>}
    </pre>
  );
}
