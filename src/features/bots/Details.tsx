// Every step of one task, as the agent's terminal would show it: what it ran, what came back, what
// it said. The chat only has the summary.
import clsx from "clsx";
import { SquareTerminal, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button, IconButton, Spinner } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { openClaudeWorkspace } from "../claude/open";
import { fmtDuration } from "../claude/util";
import { botsApi, type Bot, type JobLog, type Step, type Where } from "./api";
import { hm, plainTool } from "./parts";
import { onStep } from "./store";

const STATE = { queued: "waiting", working: "working", done: "done", failed: "failed", stopped: "stopped" };

export function Details({ job, bot, computer, onClose }: { job: string; bot: Bot; computer: Where; onClose: () => void }) {
  const [log, setLog] = useState<JobLog | null>(null);
  const [error, setError] = useState<string | null>(null);
  const el = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const working = bot.job === job;
  useEffect(() => {
    let live = true;
    const read = () => botsApi.log(computer, job).then((l) => { if (live) { setLog(l); setError(null); } }, (e) => { if (live) setError(errMsg(e)); });
    void read();
    // (this computer sends each step; another one is asked)
    const off = computer ? undefined : onStep((j, s) => { if (j === job) setLog((l) => (l ? { ...l, steps: [...l.steps, s] } : l)); });
    const t = computer && working ? setInterval(() => void read(), 3000) : undefined;
    return () => { live = false; off?.(); clearInterval(t); };
  }, [job, computer, working]);
  useLayoutEffect(() => { if (stick.current && el.current) el.current.scrollTop = el.current.scrollHeight; }, [log?.steps.length]);
  const j = log?.job;
  return (
    <div className="flex h-full min-h-0 flex-col border-l border-line bg-app">
      <div className="flex h-9 shrink-0 items-center gap-2 border-b border-line px-3">
        <span className="text-[11px] font-semibold tracking-wider text-muted uppercase">Details</span>
        <span className="min-w-0 flex-1 truncate text-xs text-muted" title={j?.title}>{j?.title}</span>
        {log?.session && !computer && !working && (
          <Button size="sm" title="Go on with this conversation yourself, in Claude Code" onClick={() => openClaudeWorkspace(log.session!.folder, { sessionId: log.session!.id, providerId: j?.provider, title: bot.name })}><SquareTerminal className="size-3.5" />Open in a terminal</Button>
        )}
        <IconButton title="Close" onClick={onClose}><X className="size-4" /></IconButton>
      </div>
      {j && <div className="flex shrink-0 flex-wrap gap-x-3 border-b border-line px-3 py-1.5 text-[11px] text-faint"><span className={j.state === "failed" ? "text-danger" : j.state === "working" ? "text-accent" : undefined}>{STATE[j.state]}</span><span>{hm(j.startedAt ?? j.createdAt)}{j.finishedAt ? `, took ${fmtDuration(j.finishedAt - (j.startedAt ?? j.createdAt))}` : ""}</span></div>}
      <div ref={el} className="selectable min-h-0 flex-1 overflow-auto px-3 py-2 font-mono text-xs leading-5" onScroll={(e) => { const x = e.currentTarget; stick.current = x.scrollHeight - x.scrollTop - x.clientHeight < 40; }}>
        {error ? <span className="text-danger">{error}</span> : !log ? <Spinner /> : log.steps.length === 0 ? <span className="text-faint">{j?.state === "queued" ? "It hasn't started yet." : "The steps of this task aren't kept any more."}</span> : log.steps.map((s, n) => <Line key={n} s={s} />)}
      </div>
    </div>
  );
}

function Line({ s }: { s: Step }) {
  const [all, setAll] = useState(false);
  if (s.kind === "output") {
    const lines = s.text.split("\n");
    const long = lines.length > 8;
    return (
      <div className="mb-1 border-l-2 border-line pl-2.5 whitespace-pre-wrap break-words text-faint">
        {all || !long ? s.text : lines.slice(0, 8).join("\n")}
        {long && <button className="block text-muted hover:text-fg" onClick={() => setAll(!all)}>{all ? "Less" : `… ${lines.length - 8} more lines`}</button>}
      </div>
    );
  }
  return (
    <div title={hm(s.at)} className={clsx("mt-1 whitespace-pre-wrap break-words", s.kind === "tool" ? "text-info" : s.kind === "problem" ? "text-danger" : s.kind === "start" ? "mt-3 text-faint first:mt-0" : "text-fg")}>
      {s.kind === "tool" ? `› ${plainTool(s.text)}` : s.kind === "start" ? `— ${hm(s.at)} · ${s.text}` : s.text}
    </div>
  );
}
