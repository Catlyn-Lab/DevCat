// Who works with whom, and when: the project's bots as a map, and their last 24 hours.
import clsx from "clsx";
import { Clock, Monitor, Send, User } from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { whenNext } from "../agent/schedule";
import { fmtDuration } from "../claude/util";
import type { Bot, Job } from "./api";
import { DAY, bar, hm, links, statusText } from "./logic";
import { Dot } from "./parts";

export interface Placed { bot: Bot; computer: string | null; where: string }

export function useMinute() {
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const t = setInterval(() => setNow(Date.now()), 60_000); return () => clearInterval(t); }, []);
  return now;
}

export function MapView({ placed, jobs, onOpen }: { placed: Placed[]; jobs: Job[]; onOpen: (p: Placed) => void }) {
  const now = useMinute();
  const admin = placed.find((p) => p.bot.admin && !p.computer);
  const rest = placed.filter((p) => !p.bot.admin);
  const perRow = 4;
  const rows = Math.ceil(rest.length / perRow);
  const height = 196 + rows * 116;
  const at = useMemo(() => {
    const m = new Map<string, { x: number; y: number }>();
    if (admin) m.set(admin.bot.id, { x: 50, y: 120 });
    rest.forEach((p, i) => {
      const row = Math.floor(i / perRow);
      const inRow = Math.min(perRow, rest.length - row * perRow);
      m.set(p.bot.id, { x: ((i % perRow) + 0.5) * (100 / inRow), y: 236 + row * 116 });
    });
    return m;
  }, [admin, rest]);
  const between = links(jobs, placed.map((p) => p.bot), now);
  const line = (a: { x: number; y: number }, b: { x: number; y: number }, key: string, on: boolean, strong: boolean) => (
    <path key={key} d={`M ${a.x} ${a.y} C ${a.x} ${(a.y + b.y) / 2}, ${b.x} ${(a.y + b.y) / 2}, ${b.x} ${b.y}`} fill="none" vectorEffect="non-scaling-stroke" stroke={on ? "var(--color-accent)" : "var(--color-line)"} strokeWidth={strong ? 2 : 1} strokeDasharray={strong ? undefined : "4 4"} />
  );
  const centre = at.get(admin?.bot.id ?? "");
  return (
    <div className="h-full overflow-y-auto px-4">
      <div className="mx-auto flex max-w-[980px] flex-col gap-8 py-5">
        <section className="flex flex-col gap-2">
          <Head title="Who works with whom" hint="A full line: they gave each other work in the last 24 hours. Orange: now." />
          <div className="relative" style={{ height }}>
            <svg className="absolute inset-0 size-full" viewBox={`0 0 100 ${height}`} preserveAspectRatio="none" aria-hidden>
              {centre && line({ x: 50, y: 30 }, centre, "you", false, true)}
              {centre && rest.map((p) => (between.some((l) => (l.a === p.bot.id && l.b === admin!.bot.id) || (l.b === p.bot.id && l.a === admin!.bot.id)) ? null : line(centre, at.get(p.bot.id)!, `t${p.bot.id}`, false, false)))}
              {between.map((l) => at.get(l.a) && at.get(l.b) && line(at.get(l.a)!, at.get(l.b)!, l.a + l.b, l.active, true))}
            </svg>
            <Node x={50} y={30}><div className="flex items-center gap-1.5 rounded-full border border-line bg-panel px-3 py-1.5"><User className="size-3.5 text-info" />You</div></Node>
            {placed.map((p) => at.has(p.bot.id) && (
              <Node key={(p.computer ?? "") + p.bot.id} x={at.get(p.bot.id)!.x} y={at.get(p.bot.id)!.y}>
                <button onClick={() => onOpen(p)} title={p.bot.role} className={clsx("flex w-44 flex-col gap-0.5 rounded-lg border bg-panel px-2.5 py-2 text-left hover:bg-hover", p.bot.status === "working" ? "border-accent/60" : p.bot.status === "asks" ? "border-warn/60" : "border-line")}>
                  <span className="flex items-center gap-1.5 font-medium"><Dot status={p.bot.status} /><span className="min-w-0 flex-1 truncate">{p.bot.name}</span>{p.bot.telegram?.enabled && <Send className="size-3 text-info" aria-label="On Telegram" />}{p.bot.plans?.some((x) => x.enabled) && <Clock className="size-3 text-muted" aria-label="Has plans" />}</span>
                  <span className="line-clamp-2 min-h-8 text-[11px] leading-4 text-muted">{statusText(p.bot)}</span>
                  <span className="flex items-center gap-1 text-[11px] text-faint"><Monitor className="size-3" /><span className="truncate">{p.where}</span></span>
                </button>
              </Node>
            ))}
          </div>
        </section>
        <Hours placed={placed} jobs={jobs} now={now} />
      </div>
    </div>
  );
}

const Head = ({ title, hint }: { title: string; hint: string }) => <div><div className="font-medium">{title}</div><div className="text-xs text-muted">{hint}</div></div>;
const Node = ({ x, y, children }: { x: number; y: number; children: ReactNode }) => <div className="absolute -translate-x-1/2 -translate-y-1/2" style={{ left: `${x}%`, top: y }}>{children}</div>;

function Hours({ placed, jobs, now }: { placed: Placed[]; jobs: Job[]; now: number }) {
  const local = placed.filter((p) => !p.computer);
  const ticks = Array.from({ length: 9 }, (_, i) => now - DAY + (i * DAY) / 8);
  const next = local.flatMap((p) => p.bot.plans.filter((x) => x.enabled && x.nextMs).map((x) => ({ p, at: x.nextMs!, text: x.text }))).sort((a, b) => a.at - b.at).slice(0, 5);
  return (
    <section className="flex flex-col gap-2">
      <Head title="The last 24 hours" hint="Each bar is a task. Point at one to see it. Red didn't work out." />
      <div className="flex flex-col">
        {local.map((p) => {
          const mine = jobs.filter((j) => j.bot === p.bot.id).map((j) => ({ j, b: bar(j, now) })).filter((x) => x.b);
          const worked = mine.reduce((n, { j }) => n + ((j.finishedAt ?? now) - Math.max(j.startedAt!, now - DAY)), 0);
          return (
            <div key={p.bot.id} className="flex h-8 items-center gap-3">
              <span className="w-28 shrink-0 truncate text-xs">{p.bot.name}</span>
              <div className="relative h-full flex-1 border-b border-line/60">
                {ticks.slice(1, -1).map((t) => <span key={t} className="absolute top-0 h-full w-px bg-line/40" style={{ left: `${((t - (now - DAY)) / DAY) * 100}%` }} />)}
                {mine.map(({ j, b }) => <span key={j.id} title={`${j.title}\n${hm(j.startedAt!)}, ${fmtDuration((j.finishedAt ?? now) - j.startedAt!)}, ${j.state}`} className={clsx("absolute top-2 h-4 min-w-1 rounded-sm", j.state === "failed" ? "bg-danger" : j.state === "working" ? "bg-accent" : "bg-info")} style={{ left: `${b!.left}%`, width: `calc(${b!.width}% - 1px)` }} />)}
              </div>
              <span className="w-16 shrink-0 text-right text-[11px] text-faint">{worked ? fmtDuration(worked).replace(/ 0s$/, "") : "–"}</span>
            </div>
          );
        })}
        <div className="flex gap-3 pt-1"><span className="w-28 shrink-0" /><div className="relative h-4 flex-1">{ticks.map((t, i) => <span key={t} className={clsx("absolute text-[10px] text-faint", i === 0 ? "" : i === 8 ? "-translate-x-full" : "-translate-x-1/2")} style={{ left: `${(i / 8) * 100}%` }}>{i === 8 ? "now" : hm(t)}</span>)}</div><span className="w-16 shrink-0" /></div>
      </div>
      {next.length > 0 && <div className="flex flex-col gap-1 pt-2 text-xs"><span className="text-muted">Next by the clock</span>{next.map((n, i) => <span key={i} className="flex gap-2"><span className="w-28 shrink-0 truncate">{n.p.bot.name}</span><span className="w-32 shrink-0 text-muted">{whenNext(n.at, now)}</span><span className="min-w-0 truncate text-muted">{n.text}</span></span>)}</div>}
    </section>
  );
}
