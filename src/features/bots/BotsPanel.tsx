// Sidebar: the bots. Each project with its Admin, its bots here and on the other computers, and the
// topics they work on together (each opens its group chat); then what a bot does on its own. With a project focused, only that project's.
import clsx from "clsx";
import { Bell, BellOff, Bot as BotIcon, ChevronRight, MessageSquare, Monitor, Pause, Pencil, Play, Plus, Radar, RefreshCw, EyeOff, Settings2, Square } from "lucide-react";
import { useEffect, useState } from "react";
import { Button, IconButton, Spin, Spinner } from "../../components/ui";
import type { Project } from "../../lib/types";
import { useConnections } from "../../store/connections";
import { OldBackground } from "../mobile/OldBackground";
import { shownState, useComputers } from "../computers/store";
import { useContextMenu, type MenuItem } from "../connections/ContextMenu";
import { botsApi, type Bot, type Where } from "./api";
import { Dot, statusText } from "./parts";
import { TELL, when, type Room } from "./logic";
import { act, actOn, loadState, openAdmin, openBot, openRoom, openTeam, refreshBots, useBots, useUnreachable } from "./store";
import { RenameTopic, useRooms } from "./TopicView";

export function BotsActions() {
  const refreshing = useBots((s) => s.refreshing);
  const settings = useBots((s) => s.states[""]?.settings);
  const menu = useContextMenu();
  const items: MenuItem[] = TELL.map(([v, l]) => ({ label: `${settings?.notify === v ? "✓ " : ""}Phone: ${l.toLowerCase()}`, onClick: () => void act(() => botsApi.settings({ notify: v })) }));
  return (
    <span className="flex items-center gap-0.5">
      <IconButton title={`Notifications of your bots on the phone: ${TELL.find(([v]) => v === settings?.notify)?.[1].toLowerCase() ?? "every message"}`} onClick={(e) => menu.show(e, items)}>{settings?.notify === "off" ? <BellOff className="size-4" /> : <Bell className="size-4" />}</IconButton>
      <IconButton title="Refresh: read the bots here and on your other computers again" disabled={refreshing} onClick={() => void refreshBots()}>{refreshing ? <Spin icon={RefreshCw} className="size-4" /> : <RefreshCw className="size-4" />}</IconButton>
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
  const conn = useComputers((s) => s.conn);
  const rooms = useRooms();
  const projects = useConnections((s) => s.projects);
  const focus = useConnections((s) => s.focusProjectId);
  useEffect(() => { void loadState(); }, []);
  const here = states[""];
  if (!here) return <div className="flex justify-center p-4 text-xs text-danger">{error ?? <Spinner />}</div>;
  const others = Object.entries(states).filter(([c]) => c);
  const on = (c: string) => computers.some((x) => x.id === c && shownState(x, conn[c]) === "online");
  const name = (c: string) => computers.find((x) => x.id === c)?.name ?? "Another computer";
  const has = (p: Project) => here.bots.some((b) => b.projectId === p.id) || others.some(([, s]) => s.bots.some((b) => b.project.toLowerCase() === p.name.toLowerCase()));
  const shown = projects.filter((p) => (focus ? p.id === focus : has(p)));
  // (bots of a project that only the other computer has)
  const foreign = focus ? [] : others.map(([c, s]) => ({ c, bots: s.bots.filter((b) => !projects.some((p) => p.name.toLowerCase() === b.project.toLowerCase())) })).filter((x) => x.bots.length);
  const topicsOf = (p: string) => rooms.filter((r) => r.project.toLowerCase() === p.toLowerCase());
  const together = new Set(rooms.flatMap((r) => r.jobs));
  const names = new Map(here.bots.map((b) => [b.id, b]));
  // (work of several bots is in its topic)
  const jobs = here.jobs.filter((j) => !together.has(`/${j.id}`) && (j.state === "working" || j.state === "queued") && j.kind !== "reply" && (!focus || names.get(j.bot)?.projectId === focus));
  return (
    <div className="flex h-full flex-col overflow-y-auto pb-3">
      <OldBackground className="border-b border-line" />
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
        const away = others.map(([c, s]) => ({ c, bots: s.bots.filter((b) => b.project.toLowerCase() === p.name.toLowerCase()) })).filter((x) => x.bots.length);
        return (
          <section key={p.id} className="border-b border-line pb-1">
            <button onClick={() => void openAdmin(p)} className="flex w-full items-center gap-2.5 px-3 py-2 text-left hover:bg-hover">
              <span className="relative flex size-7 shrink-0 items-center justify-center rounded-md bg-accent/15"><BotIcon className="size-4 text-accent" />{!!admin?.needs && <span className="absolute -top-0.5 -right-0.5 size-2 rounded-full bg-warn" />}</span>
              <span className="flex min-w-0 flex-1 flex-col"><span className="truncate">Admin</span><span className="truncate text-[11px] text-faint">{admin ? (admin.status === "idle" ? "Ready" : statusText(admin)) : "Tell it which bots you need"} · {p.name}</span></span>
            </button>
            {away.length > 0 && mine.length > 1 && <Computer name="This computer" online />}
            {mine.filter((b) => !b.admin).map((b) => <Row key={b.id} bot={b} computer={null} />)}
            {away.map(({ c, bots }) => <div key={c}><Computer name={name(c)} online={on(c)} id={c} />{bots.map((b) => <Row key={b.id} bot={b} computer={c} />)}</div>)}
            <Topics rooms={topicsOf(p.name)} />
          </section>
        );
      })}
      {foreign.map(({ c, bots }) => (
        <section key={c} className="border-b border-line pb-1">
          <Computer name={name(c)} online={on(c)} id={c} />
          {bots.map((b) => <Row key={b.id} bot={b} computer={c} note={`${statusText(b)} · ${b.project}`} />)}
          {[...new Set(bots.map((b) => b.project))].map((p) => <Topics key={p} rooms={topicsOf(p)} />)}
        </section>
      ))}
      {jobs.length > 0 && (
        <section className="pt-2">
          <div className="px-3 pb-1 text-[11px] font-semibold tracking-wider text-muted uppercase">On their own <span className="font-normal text-faint">{jobs.length}</span></div>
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

function Computer({ name, online, id }: { name: string; online: boolean; id?: string }) {
  const why = useUnreachable(id);
  return (
    <>
      <div className="flex items-center gap-1.5 px-3 pt-1.5 pb-0.5 text-xs text-muted" title={why || undefined}><Monitor className="size-3.5" />{name}{!online ? <span className="text-faint">offline</span> : why && <span className="text-warn">doesn't answer</span>}</div>
      {online && why && <div className="selectable px-3 pb-1 pl-8 text-[11px] text-faint">{why}</div>}
    </>
  );
}

/** What bots do together: it stays here after the work is done, and opens as their group chat. */
function Topics({ rooms }: { rooms: Room[] }) {
  const [all, setAll] = useState(false);
  const shown = all ? rooms : rooms.slice(0, 8);
  if (!rooms.length) return null;
  return (
    <div className="pt-2">
      <div className="px-3 pb-0.5 text-[11px] font-semibold tracking-wider text-muted uppercase" title="What bots work on together. Each is a group chat.">Topics</div>
      {shown.map((r) => <TopicRow key={r.key} room={r} />)}
      {rooms.length > shown.length && <button className="px-4 py-1 text-[11px] text-faint hover:text-fg" onClick={() => setAll(true)}>{rooms.length - shown.length} more</button>}
    </div>
  );
}

function TopicRow({ room: r }: { room: Room }) {
  const menu = useContextMenu();
  const [naming, setNaming] = useState(false);
  const mine = r.parts.find((p) => !p.computer);
  const items: MenuItem[] = [
    { label: "Group chat", icon: <MessageSquare className="size-3.5" />, onClick: () => openRoom(r) },
    ...(mine ? [
      { label: "Rename…", icon: <Pencil className="size-3.5" />, onClick: () => setNaming(true) },
      { label: "Take off the list", icon: <EyeOff className="size-3.5" />, onClick: () => void act(() => botsApi.topicHide(mine.id)).then(() => loadState()) },
    ] : []),
  ];
  return (
    <>
      <button onClick={() => openRoom(r)} onContextMenu={(e) => menu.show(e, items)} title={`${r.name}: ${r.members.map((m) => m.name).join(", ")}`} className="flex w-full items-center gap-2 px-3 py-1.5 pl-4 text-left hover:bg-hover">
        <Dot status={r.needs ? "asks" : r.jobs.length ? "working" : "paused"} />
        <span className="flex min-w-0 flex-1 flex-col"><span className="truncate">{r.name}</span><span className="truncate text-[11px] text-faint">{r.needs ? <span className="text-warn">needs you · </span> : r.jobs.length ? <span className="text-accent">working · </span> : null}{r.members.map((m) => m.name).join(", ")}</span></span>
        <span className="shrink-0 text-[11px] text-faint">{when(r.at, Date.now())}</span>
      </button>
      {menu.element}
      {naming && mine && <RenameTopic id={mine.id} name={r.name} onClose={() => setNaming(false)} />}
    </>
  );
}

function Row({ bot: b, computer, note }: { bot: Bot; computer: Where; note?: string }) {
  const menu = useContextMenu();
  const away = useUnreachable(computer);
  const items: MenuItem[] = [
    { label: "Chat", icon: <MessageSquare className="size-3.5" />, onClick: () => openBot(b, computer) },
    ...(computer ? [] : [{ label: "Rules and settings", icon: <Settings2 className="size-3.5" />, onClick: () => openBot(b, null, "setup") }]),
    "separator",
    { label: b.paused ? "Switch on" : "Switch off", icon: b.paused ? <Play className="size-3.5" /> : <Pause className="size-3.5" />, onClick: () => void act(() => botsApi.pause(computer, b.id, !b.paused)).then(() => loadState(computer)) },
    ...(b.job ? [{ label: "Stop what it does", icon: <Square className="size-3.5" />, onClick: () => void actOn(computer, () => botsApi.stop(computer, b.id)) }] : []),
  ];
  return (
    <button onClick={() => openBot(b, computer)} onContextMenu={(e) => menu.show(e, items)} title={b.role} className="group flex w-full items-center gap-2 px-3 py-1.5 pl-4 text-left hover:bg-hover">
      <Dot status={away ? "paused" : b.status} />
      <span className="flex min-w-0 flex-1 flex-col"><span className={clsx("truncate", b.paused && "text-muted")}>{b.name}</span><span className={clsx("truncate text-[11px]", b.status === "asks" && !away ? "text-warn" : "text-faint")}>{away ? b.role || "can't be reached now" : note ?? statusText(b)}</span></span>
      <ChevronRight className="size-3.5 text-faint opacity-0 group-hover:opacity-100" />
      {menu.element}
    </button>
  );
}
