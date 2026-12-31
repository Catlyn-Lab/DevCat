// Sidebar: the bots. Each project with its Admin, its bots here and on the other computers, and
// the work that is going on. With a project focused, only that project's.
import clsx from "clsx";
import { Bell, BellOff, Bot as BotIcon, ChevronRight, MessageSquare, Monitor, Pause, Play, Plus, Radar, Settings2, Square } from "lucide-react";
import { useEffect } from "react";
import { Button, IconButton, Spinner } from "../../components/ui";
import type { Project } from "../../lib/types";
import { useConnections } from "../../store/connections";
import { useComputers } from "../computers/store";
import { useContextMenu, type MenuItem } from "../connections/ContextMenu";
import { botsApi, type Bot, type Where } from "./api";
import { Dot, statusText } from "./parts";
import { TELL } from "./logic";
import { act, loadState, openAdmin, openBot, openTeam, useBots } from "./store";

export function BotsActions() {
  const settings = useBots((s) => s.states[""]?.settings);
  const menu = useContextMenu();
  const items: MenuItem[] = TELL.map(([v, l]) => ({ label: `${settings?.notify === v ? "✓ " : ""}Phone: ${l.toLowerCase()}`, onClick: () => void act(() => botsApi.settings({ notify: v })) }));
  return (
    <span className="flex items-center gap-0.5">
      <IconButton title={`Notifications of your bots on the phone: ${TELL.find(([v]) => v === settings?.notify)?.[1].toLowerCase() ?? "every message"}`} onClick={(e) => menu.show(e, items)}>{settings?.notify === "off" ? <BellOff className="size-4" /> : <Bell className="size-4" />}</IconButton>
      <IconButton title="Find bots that already run on this computer" onClick={() => useBots.setState({ finding: true })}><Radar className="size-4" /></IconButton>
      <IconButton title="New bot: tell the Admin what you need" onClick={openTeam}><Plus className="size-4" /></IconButton>
      {menu.element}
    </span>
  );
}

export default function BotsPanel() {
  const states = useBots((s) => s.states);
  const error = useBots((s) => s.error);
  const computers = useComputers((s) => s.computers);
  const projects = useConnections((s) => s.projects);
  const focus = useConnections((s) => s.focusProjectId);
  useEffect(() => { void loadState(); }, []);
  const here = states[""];
  if (!here) return <div className="flex justify-center p-4 text-xs text-danger">{error ?? <Spinner />}</div>;
  const others = Object.entries(states).filter(([c]) => c);
  const name = (c: string) => computers.find((x) => x.id === c)?.name ?? "Another computer";
  const has = (p: Project) => here.bots.some((b) => b.projectId === p.id) || others.some(([, s]) => s.bots.some((b) => !b.admin && b.project.toLowerCase() === p.name.toLowerCase()));
  const shown = projects.filter((p) => (focus ? p.id === focus : has(p)));
  // (bots of a project that only the other computer has)
  const foreign = focus ? [] : others.flatMap(([c, s]) => s.bots.filter((b) => !b.admin && !projects.some((p) => p.name.toLowerCase() === b.project.toLowerCase())).map((b) => ({ c, b })));
  const names = new Map(here.bots.map((b) => [b.id, b]));
  const jobs = here.jobs.filter((j) => (j.state === "working" || j.state === "queued") && j.kind !== "reply" && (!focus || names.get(j.bot)?.projectId === focus));
  return (
    <div className="flex h-full flex-col overflow-y-auto pb-3">
      {error && <div className="selectable border-b border-line bg-danger/10 px-3 py-2 text-xs text-danger">{error}</div>}
      {shown.length === 0 && foreign.length === 0 && (
        <div className="flex flex-col items-center gap-2 px-6 py-8 text-center text-xs text-faint">
          <BotIcon className="size-6" /><span>Bots work by themselves in your projects, day and night, and ask you when they need you.</span>
          <Button variant="primary" size="sm" onClick={openTeam}>Start</Button>
          <button className="hover:text-fg" onClick={() => useBots.setState({ finding: true })}>Find bots that already run here</button>
        </div>
      )}
      {shown.map((p) => {
        const mine = here.bots.filter((b) => b.projectId === p.id);
        const admin = mine.find((b) => b.admin);
        const away = others.map(([c, s]) => ({ c, bots: s.bots.filter((b) => !b.admin && b.project.toLowerCase() === p.name.toLowerCase()) })).filter((x) => x.bots.length);
        return (
          <section key={p.id} className="border-b border-line pb-1">
            <button onClick={() => void openAdmin(p)} className="flex w-full items-center gap-2.5 px-3 py-2 text-left hover:bg-hover">
              <span className="relative flex size-7 shrink-0 items-center justify-center rounded-md bg-accent/15"><BotIcon className="size-4 text-accent" />{!!admin?.needs && <span className="absolute -top-0.5 -right-0.5 size-2 rounded-full bg-warn" />}</span>
              <span className="flex min-w-0 flex-1 flex-col"><span className="truncate">Admin</span><span className="truncate text-[11px] text-faint">{admin ? (admin.status === "idle" ? "Ready" : statusText(admin)) : "Tell it which bots you need"} · {p.name}</span></span>
            </button>
            {away.length > 0 && mine.length > 1 && <Computer name="This computer" online />}
            {mine.filter((b) => !b.admin).map((b) => <Row key={b.id} bot={b} computer={null} />)}
            {away.map(({ c, bots }) => <div key={c}><Computer name={name(c)} online />{bots.map((b) => <Row key={b.id} bot={b} computer={c} />)}</div>)}
          </section>
        );
      })}
      {foreign.length > 0 && <section className="border-b border-line pb-1">{foreign.map(({ c, b }) => <Row key={c + b.id} bot={b} computer={c} note={`${name(c)} · ${b.project}`} />)}</section>}
      {jobs.length > 0 && (
        <section className="pt-2">
          <div className="px-3 pb-1 text-[11px] font-semibold tracking-wider text-muted uppercase">Work <span className="font-normal text-faint">{jobs.length}</span></div>
          {jobs.map((j) => {
            const b = names.get(j.bot);
            return b && (
              <div key={j.id} className="group flex items-center gap-1 px-3 py-1 hover:bg-hover">
                <button className="flex min-w-0 flex-1 flex-col text-left" onClick={() => openBot(b)}><span className="truncate" title={j.title}>{j.title}</span><span className="text-[11px] text-faint"><span className={clsx(j.state === "working" && "text-accent")}>{j.state === "working" ? "working" : "waiting"}</span> · {b.name}</span></button>
                <IconButton title={j.state === "working" ? "Stop" : "Don't do this"} className="opacity-0 group-hover:opacity-100" onClick={() => void act(() => (j.state === "working" ? botsApi.stop(null, j.bot) : botsApi.cancel(null, j.id)))}><Square className="size-3" /></IconButton>
              </div>
            );
          })}
        </section>
      )}
    </div>
  );
}

const Computer = ({ name, online }: { name: string; online: boolean }) => <div className="flex items-center gap-1.5 px-3 pt-1.5 pb-0.5 text-xs text-muted"><Monitor className="size-3.5" />{name}{!online && <span className="text-faint">offline</span>}</div>;

function Row({ bot: b, computer, note }: { bot: Bot; computer: Where; note?: string }) {
  const menu = useContextMenu();
  const items: MenuItem[] = [
    { label: "Chat", icon: <MessageSquare className="size-3.5" />, onClick: () => openBot(b, computer) },
    ...(computer ? [] : [{ label: "Rules and settings", icon: <Settings2 className="size-3.5" />, onClick: () => openBot(b, null, "setup") }]),
    "separator",
    { label: b.paused ? "Switch on" : "Switch off", icon: b.paused ? <Play className="size-3.5" /> : <Pause className="size-3.5" />, onClick: () => void act(() => botsApi.pause(computer, b.id, !b.paused)).then(() => loadState(computer)) },
    ...(b.job ? [{ label: "Stop what it does", icon: <Square className="size-3.5" />, onClick: () => void act(() => botsApi.stop(computer, b.id)) }] : []),
  ];
  return (
    <button onClick={() => openBot(b, computer)} onContextMenu={(e) => menu.show(e, items)} title={b.role} className="group flex w-full items-center gap-2 px-3 py-1.5 pl-4 text-left hover:bg-hover">
      <Dot status={b.status} />
      <span className="flex min-w-0 flex-1 flex-col"><span className={clsx("truncate", b.paused && "text-muted")}>{b.name}</span><span className={clsx("truncate text-[11px]", b.status === "asks" ? "text-warn" : "text-faint")}>{note ?? statusText(b)}</span></span>
      <ChevronRight className="size-3.5 text-faint opacity-0 group-hover:opacity-100" />
      {menu.element}
    </button>
  );
}
