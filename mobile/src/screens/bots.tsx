// The user's bots on the phone: the Bots tab (what waits for an answer, the topics: group chats with the
// bots the user chose, and the projects' bots), a topic's group chat, each bot's chat (what it did and
// what it needs, in a few words), both with a tab of the cards to answer (botcards.tsx), the steps behind a task, their last 24 hours, and what
// a bot is told. Setting bots up stays at the computer; a rule changes here only by saying yes to
// the Admin's card.
import clsx from "clsx";
import { ArrowDown, ArrowUp, ArrowUpRight, Ban, Bell, BellOff, Bot as BotIcon, Check, ChevronRight, CircleHelp, Clock, FileText, ImagePlus, Info, ListTree, MessageSquareShare, Monitor, Paperclip, Pencil, Play, Plus, Power, RefreshCw, Send, ShieldQuestion, Square, Trash2, TriangleAlert, Users, X } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { whenNext } from "../../../src/features/agent/scheduleText";
import { useFollow } from "../../../src/features/bots/follow";
import { useMentions } from "../../../src/features/bots/useMentions";
import type { Bot, BotStatus, Item as Entry, Job, Remind, Step, Tell, Waiting } from "../../../src/features/bots/api";
import { DAY, DAYS, EVERYONE, HAND_MAX, HELPER, REMIND, REMIND_MINUTES, TELL, agentName, agentsText, bar, byUser, cantPass, cardLine, chatTitle, gotBy, helpers, hm, links, membersFor, mentioned, nothingNew, pairedAs, pickable, plainText, plainTool, remindText, rooms as roomsOf, statusText, talk, toNames, toWhom, topicOrder, waitingIn, waitsAt, waitsText, when, withoutQuiet, type Helper, type Room, type RoomEntry, type RoomMember } from "../../../src/features/bots/logic";
import { basename } from "../../../src/features/agent/model";
import { bots, leaveRoom, loadBots, loadChat, loadRoom, look, openOn, refreshBots, showChat, useBots } from "../lib/bots";
import { focusedProject, loadFocus, useFocus } from "../lib/focus";
import { errMsg } from "../lib/rpc";
import { host, nav, toastErr, useApp, useKept } from "../lib/store";
import { openData, uploadPasteImage } from "../lib/transfer";
import { Badge, Btn, Card, Confirm, Empty, ErrorBox, Field, IconBtn, Input, Item, Loading, Note, OfflineNote, Screen, Section, Sheet, Spinner, TextArea, Toggle, duration, useLoad } from "../ui";
import type { AiConversation, Route } from "../lib/types";
import { ProjectBar } from "./focus";
import { CardOf, RuleList, tried } from "./botcards";
import { Markdown } from "./files";

const TONE: Record<BotStatus, string> = { working: "bg-accent", asks: "bg-warn", paused: "bg-faint/40", queued: "bg-info", noTokens: "bg-danger", elsewhere: "bg-faint", idle: "bg-ok" };
const Dot = ({ status }: { status: BotStatus }) => <span className={clsx("inline-block size-2.5 shrink-0 rounded-full", TONE[status])} />;
/** Changes are for a phone with full access. */
const useReadonly = () => useApp((s) => s.machines.find((m) => m.id === s.current)?.access === "readonly");
const useBot = (id: string) => useBots((s) => s.state?.bots.find((b) => b.id === id));
const openBot = (b: Bot) => nav.push({ s: "botchat", botId: b.id });

/** Every minute: times and bars move on. */
function useMinute() {
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const t = setInterval(() => setNow(Date.now()), 60_000); return () => clearInterval(t); }, []);
  return now;
}

/** The chat (a bot's, a topic's) where a card waits, open at it. */
const reviewOf = (w: Waiting): Route => (w.topic ? { s: "botroom", topic: w.topic, item: w.item.id, botId: w.bot, tab: "review" } : { s: "botchat", botId: w.bot, item: w.item.id, tab: "review" });

const summary = (list: Bot[]) => {
  const n = (s: BotStatus) => list.filter((b) => b.status === s).length;
  const of = [[n("asks"), "needs you", "need you"], [n("working"), "working", "working"], [n("noTokens"), "out of tokens", "out of tokens"]] as const;
  return of.filter(([x]) => x > 0).map(([x, one, many]) => `${x} ${x === 1 ? one : many}`).join(" · ") || `${list.length} ${list.length === 1 ? "bot" : "bots"}, all quiet`;
};

// ------------------------------------------------------------------ the Bots tab

/** The topics of this computer's bots. */
function useTopics(): Room[] {
  const state = useBots((s) => s.state);
  return useMemo(() => (state ? roomsOf({ "": state }, () => "") : []), [state]);
}

/** The Bots tab: what waits for the user first, then the topics (what goes on before the rest), then each
 *  project's bots. It's always there, and says why when it has nothing to show. */
export function Bots() {
  const { state, unknown, error, waiting } = useBots();
  const online = useApp((s) => s.conn[s.current ?? ""]?.state === "online");
  const machine = useApp((s) => s.machines.find((m) => m.id === s.current));
  const readonly = useReadonly();
  const focus = focusedProject(useFocus());
  const topics = useTopics();
  const [bell, setBell] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => { void loadBots(); }, []);
  const refresh = async () => { setBusy(true); await refreshBots(); setBusy(false); };
  const all = state?.bots ?? [];
  const mine = focus ? all.filter((b) => b.projectId === focus.id) : all;
  const teams = [...new Set(mine.map((b) => b.projectId))].map((id) => mine.filter((b) => b.projectId === id));
  const working = all.filter((b) => b.status === "working").length;
  // (the bots of the computers this one is connected to. A tap goes to that computer, where they're talked to)
  const machines = useApp((s) => s.machines);
  const [going, setGoing] = useState("");
  const go = async (to: string, b: { name: string; project: string; admin: boolean }) => {
    setGoing(b.name + b.project);
    await tried(async () => { const id = await openOn(to, b); if (id) nav.push({ s: "botchat", botId: id }); });
    setGoing("");
  };
  const others = (state?.others ?? []).map((o) => ({ ...o, bots: o.bots.filter((b) => (!focus || b.project.toLowerCase() === focus.name.toLowerCase())) })).filter((o) => o.bots.length > 0);
  const sub = waiting.length ? `${waiting.length} to review${working ? ` · ${working} working` : ""}` : summary(all);
  return (
    <Screen title="Bots" sub={state ? (all.length ? sub : "Agents that work by themselves") : undefined} tab="bots" className="space-y-2.5 p-3"
      right={<><IconBtn label="Refresh" onClick={() => void refresh()}>{busy ? <Spinner /> : <RefreshCw className="size-5" />}</IconBtn>{state && <BellButton onClick={() => setBell(true)} />}</>}>
      <ProjectBar />
      <OfflineNote />
      {unknown ? (
        <Empty icon={<BotIcon className="size-8" />} title={`${machine?.name ?? "The computer"} has no bots for the phone yet`}>
          <p>The DevCat this phone talks to there{machine?.appVersion ? ` is ${machine.appVersion}` : " is too old"}. Bots need 0.45 or later.</p>
          <p className="mt-2">You updated it already? Then an older DevCat still runs in the background there. On the computer, open <b className="text-fg">Mobile</b> (the phone button) and press <b className="text-fg">Restart it</b>.</p>
        </Empty>
      ) : !state ? (error ? <ErrorBox error={error} onRetry={() => void loadBots()} /> : online ? <Loading /> : <Empty icon={<BotIcon className="size-8" />} title="Your bots show here once the computer is connected" />) : (
        <>
          <NeedsReview topics={topics} projects={!focus && teams.length > 1} />
          {teams.length > 0 && <Topics teams={teams} topics={topics.filter((r) => teams.some((t) => r.project.toLowerCase() === t[0].project.toLowerCase()))} />}
          {teams.map((t) => <Team key={t[0].projectId} team={t} topics={topics} named={teams.length > 1} />)}
          {teams.length === 0 && (readonly ? <Empty icon={<BotIcon className="size-8" />} title={focus ? `No bots for ${focus.name} yet` : "No bots yet"}>They are made on the computer, or on a phone with full access.</Empty> : (
            <Empty icon={<BotIcon className="size-8" />} title={focus ? `No bots for ${focus.name} yet` : "No bots yet"}>
              <p>They work by themselves in your projects, day and night, and ask you when they need you.</p>
              <Btn variant="primary" className="mt-3" onClick={() => nav.push({ s: "botstart" })}>Make the first one</Btn>
            </Empty>
          ))}
          {others.map((o) => { const to = pairedAs(machines, o.name, machine?.id); return (
            <div key={o.name} className="space-y-1.5">
              <Section>On {o.name}</Section>
              {o.bots.map((b) => <Item key={b.name + b.project} icon={going === b.name + b.project ? <Spinner /> : <Dot status={b.status} />} title={b.admin ? "Admin" : b.name} meta={`${statusText({ ...b, doing: null, tokensAt: null, last: null })} · ${b.project}`} chevron={!!to} onClick={to && !going ? () => void go(to, b) : undefined} />)}
              {!to && <Note><Monitor className="mr-1 inline size-3.5" />They run on <b>{o.name}</b>. To talk to them, pair this phone with {o.name} too and switch to it (More → Switch computer).</Note>}
            </div>
          ); })}
        </>
      )}
      <NotifySheet open={bell} onClose={() => setBell(false)} />
    </Screen>
  );
}

const SHOWN = 4;
/** Every card that waits for the user, one row each: a tap goes to it. */
function NeedsReview({ topics, projects }: { topics: Room[]; projects: boolean }) {
  const waiting = useBots((s) => s.waiting);
  const list = useBots((s) => s.state?.bots) ?? [];
  const now = useMinute();
  const [all, setAll] = useState(false);
  if (!waiting.length) return null;
  return (
    <div className="space-y-1.5">
      <Section right={<Badge tone="warn">{waiting.length}</Badge>}>Needs review</Section>
      {(all ? waiting : waiting.slice(0, SHOWN)).map((w) => {
        const bot = list.find((b) => b.id === w.bot);
        const topic = topics.find((r) => r.parts.some((p) => p.id === w.topic));
        const { what, text } = cardLine(w.item);
        return (
          <button key={w.item.id} onClick={() => nav.push(reviewOf(w))} className="flex w-full items-start gap-3 rounded-xl border border-warn/50 bg-warn/[0.07] px-3 py-2.5 text-left active:bg-warn/15">
            {w.item.kind === "question" ? <CircleHelp className="mt-0.5 size-4 shrink-0 text-warn" /> : <ShieldQuestion className="mt-0.5 size-4 shrink-0 text-warn" />}
            <span className="min-w-0 flex-1">
              <span className="flex items-baseline gap-2 text-[11.5px] text-muted"><span className="min-w-0 flex-1 truncate"><b className="text-fg">{bot?.admin ? "Admin" : bot?.name}</b>{topic && ` in ${topic.name}`} · {what}{projects && bot && ` · ${bot.project}`}</span><span className="shrink-0 text-faint">{since(w.item.at, now)}</span></span>
              <span className="mt-0.5 line-clamp-2 text-[13.5px] break-words">{text}</span>
            </span>
            <ChevronRight className="mt-2 size-4 shrink-0 text-faint" />
          </button>
        );
      })}
      {waiting.length > SHOWN && <Btn size="sm" variant="ghost" block onClick={() => setAll(!all)}>{all ? "Show fewer" : `Show all ${waiting.length}`}</Btn>}
    </div>
  );
}
/** "12m", "3h", "2d": how long something waits. */
const since = (ms: number, now: number) => { const m = Math.max(0, Math.round((now - ms) / 60_000)); return m < 1 ? "now" : m < 60 ? `${m}m` : m < 48 * 60 ? `${Math.round(m / 60)}h` : `${Math.round(m / 1440)}d`; };

/** The group chats: those that go on or need the user first, also ones DevCat made by itself. */
function Topics({ teams, topics }: { teams: Bot[][]; topics: Room[] }) {
  const waiting = useBots((s) => s.waiting);
  const now = useMinute();
  const readonly = useReadonly();
  const [more, setMore] = useState(false);
  const [old, setOld] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [adding, setAdding] = useState<Bot | "pick" | null>(null);
  const { running, quiet, over } = topicOrder(topics, waiting);
  // (a topic needs a bot besides the Admin)
  const able = teams.filter((t) => t.some((b) => !b.admin)).map((t) => t[0]);
  const add = !readonly && able.length > 0;
  if (!topics.length && !add) return null;
  const rest = more ? quiet : quiet.slice(0, Math.max(0, 6 - running.length));
  const project = (r: Room) => (teams.length > 1 ? r.project : undefined);
  return (
    <div className="space-y-1.5">
      <Section right={add && <button onClick={() => setAdding(able.length > 1 ? "pick" : able[0])} className="-my-1 flex items-center gap-1 rounded-full px-2 py-1 text-[12px] font-semibold tracking-normal text-accent normal-case active:bg-hover"><Plus className="size-3.5" />New topic</button>}>Topics</Section>
      {running.map((r) => <TopicItem key={r.key} room={r} now={now} project={project(r)} />)}
      {rest.map((r) => <TopicItem key={r.key} room={r} now={now} project={project(r)} />)}
      {quiet.length > rest.length && <Btn size="sm" variant="ghost" block onClick={() => setMore(true)}>{quiet.length - rest.length} more topics</Btn>}
      {!running.length && !quiet.length && <Note>{over.length ? "No topic goes on now. " : ""}A topic is a group chat with the bots you choose. You can ask the Admin for one too.</Note>}
      {over.length > 0 && <Btn size="sm" variant="ghost" block onClick={() => setOld(!old)}><ChevronRight className={clsx("size-4", old && "rotate-90")} />{over.length} finished, made by DevCat</Btn>}
      {old && over.map((r) => <TopicItem key={r.key} room={r} now={now} project={project(r)} />)}
      {old && !readonly && over.length > 0 && <Btn size="sm" variant="ghost" block className="text-danger" onClick={() => setClearing(true)}><Trash2 className="size-4" />Delete these {over.length}</Btn>}
      <Sheet open={adding === "pick"} onClose={() => setAdding(null)} title="New topic in which project?">{able.map((b) => <Item key={b.projectId} title={b.project} chevron onClick={() => setAdding(b)} />)}</Sheet>
      {adding && adding !== "pick" && <TopicSheet open project={adding.project} projectId={adding.projectId} onClose={() => setAdding(null)} onDone={(id) => nav.push({ s: "botroom", topic: id })} />}
      <Confirm open={clearing} danger title={`Delete ${over.length} topics?`} confirm="Delete" onCancel={() => setClearing(false)}
        onConfirm={() => { setClearing(false); void tried(() => Promise.all(over.map((r) => bots.topicDelete(r.parts[0].id)))).then(() => loadBots()); }}>DevCat made these by itself, one for each task bots gave each other. What was said stays in each bot's own chat.</Confirm>
    </div>
  );
}

/** A project's Admin and bots, each with what it does or said last. */
function Team({ team, topics, named }: { team: Bot[]; topics: Room[]; named: boolean }) {
  const waiting = useBots((s) => s.waiting);
  const now = useMinute();
  const others = team.filter((b) => !b.admin);
  const line = (b: Bot) => {
    const own = waiting.filter((w) => w.bot === b.id);
    // (what it asked in a topic is asked there, not here)
    const places = [...new Set(own.map((w) => w.topic).filter(Boolean))].flatMap((t) => topics.find((r) => r.parts.some((p) => p.id === t))?.name ?? []);
    const asks = own.some((w) => !w.topic);
    const agents = b.agents?.length ? ` · ${b.agents.length} agent${b.agents.length === 1 ? "" : "s"}` : "";
    const said = b.last && !nothingNew(b.last.text) ? plainText(b.last.text) : "";
    if (b.status === "asks" && !asks && places.length) return `waits for your answer in ${places.join(", ")}`;
    if (b.status === "idle") return said || (b.admin ? "Makes bots, gives them work and answers for all" : b.role || "ready");
    return statusText(b) + agents;
  };
  return (
    <div className="space-y-1.5">
      <Section>{named ? team[0].project : "Bots"}</Section>
      {[...team.filter((b) => b.admin), ...others].map((b) => {
        const n = waiting.filter((w) => w.bot === b.id && !w.topic).length;
        return <Item key={b.id} icon={<Dot status={b.status} />} title={b.admin ? "Admin" : b.name} meta={line(b)} right={n > 0 ? <Badge tone="warn">{n} to review</Badge> : b.last && <span className="shrink-0 self-start pt-0.5 text-[11px] text-faint">{when(b.last.at, now)}</span>} chevron onClick={() => openBot(b)} className={b.admin ? "!border-accent/40" : undefined} />;
      })}
      {others.length === 0 && team.some((b) => b.admin) && <Note>No bots yet. Tell the Admin what you need, like "a bot that looks after our pull requests".</Note>}
      <Item icon={<Clock className="size-4" />} title="Last 24 hours" meta="Who worked when, and every task" chevron onClick={() => nav.push({ s: "botteam", projectId: team[0].projectId })} />
    </div>
  );
}

function TopicItem({ room: r, now, project }: { room: Room; now: number; /** Named when several are shown. */ project?: string }) {
  const n = useBots((s) => s.waiting.filter((w) => r.parts.some((p) => p.id === w.topic)).length) || r.needs;
  return (
    <Item icon={<Users className="size-4 text-accent" />} title={r.name} meta={r.members.filter((m) => !m.admin || !r.made).map((m) => (m.where ? `${m.name} (on ${m.where})` : m.name)).join(", ") + (project ? ` · ${project}` : "")}
      right={n > 0 ? <Badge tone="warn">{n} to review</Badge> : r.jobs.length > 0 ? <Badge tone="accent">working</Badge> : <span className="shrink-0 text-[11.5px] text-faint">{when(r.at, now)}</span>} chevron onClick={() => nav.push({ s: "botroom", topic: r.parts[0].id })} />
  );
}

// ------------------------------------------------------------------ setting a topic up

const keyOf = (m: RoomMember) => `${m.where}/${m.name.toLowerCase()}`;
/** Its name, what it's about and which bots are in it. `room`: the one to change; none makes a new one. */
function TopicSheet({ open, onClose, ...p }: { open: boolean; onClose: () => void; project: string; projectId: string; room?: Room; onDone?: (id: string) => void; onDelete?: () => void }) {
  return <Sheet open={open} onClose={onClose} title={p.room ? "Topic" : `New topic in ${p.project}`}>{open && <TopicForm {...p} onClose={onClose} />}</Sheet>;
}
function TopicForm({ project, projectId, room, onClose, onDone, onDelete }: { project: string; projectId: string; room?: Room; onClose: () => void; onDone?: (id: string) => void; onDelete?: () => void }) {
  const state = useBots((s) => s.state);
  const [name, setName] = useState(room?.name ?? "");
  const [about, setAbout] = useState(room?.about ?? "");
  const [busy, setBusy] = useState(false);
  const all = state ? pickable({ "": state }, project, () => "") : [];
  // (a bot in it that isn't known now stays in it)
  for (const m of room?.members ?? []) if (!m.admin && !all.some((a) => keyOf(a) === keyOf(m))) all.push(m);
  const [picked, setPicked] = useState<string[]>(() => (room?.members ?? []).filter((m) => !m.admin).map(keyOf));
  const members = all.filter((m) => picked.includes(keyOf(m)));
  const save = async () => {
    setBusy(true);
    let id = "";
    const ok = await tried(async () => {
      id = await bots.topicSave({ topic: room?.parts[0].id ?? null, projectId, name: name.trim(), about: about.trim(), bots: membersFor("", members, state?.others ?? []) });
      await loadBots();
    });
    setBusy(false);
    if (ok) { onClose(); onDone?.(id); }
  };
  return (
    <>
      <Field label="Name"><Input value={name} maxLength={60} autoCapitalize="sentences" placeholder="Checkout" onChange={(e) => setName(e.target.value)} /></Field>
      <Field label="What it's about (your bots read this)"><TextArea rows={2} maxLength={600} autoCapitalize="sentences" value={about} placeholder="Everything about paying: the cart, discounts, invoices" onChange={(e) => setAbout(e.target.value)} /></Field>
      <Section>Bots in it</Section>
      {all.map((m) => { const k = keyOf(m); const on = picked.includes(k); return <Item key={k} title={m.name} meta={m.where ? `On ${m.where}` : undefined} onClick={() => setPicked(on ? picked.filter((x) => x !== k) : [...picked, k])} right={on ? <Check className="size-5 shrink-0 text-accent" /> : undefined} className={on ? "!border-accent/60" : undefined} />; })}
      <Note>The Admin is in every topic. They write to each other and to you in its group chat.</Note>
      <Btn variant="primary" block loading={busy} disabled={!name.trim() || !members.length} onClick={() => void save()}>{room ? "Save" : "Make the topic"}</Btn>
      {onDelete && <Btn variant="ghost" block className="text-danger" onClick={onDelete}><Trash2 className="size-4" />Delete this topic</Btn>}
    </>
  );
}

// ------------------------------------------------------------------ first steps

export function BotStart() {
  const focus = useFocus();
  const online = useApp((s) => s.conn[s.current ?? ""]?.state === "online");
  const [busy, setBusy] = useState<string | null>(null);
  useEffect(() => { if (online) void loadFocus(); }, [online]);
  const open = async (id: string) => {
    setBusy(id);
    await tried(async () => {
      const b = await bots.admin(id);
      await loadBots();
      nav.back();
      nav.push({ s: "botchat", botId: b.id });
    });
    setBusy(null);
  };
  return (
    <Screen title="Your bots" sub="Agents that work by themselves">
      <Card>
        <div className="space-y-1.5 text-[13px] text-muted">
          <p>Each project has an <b className="text-fg">Admin</b>. Tell it in your own words what you need: it makes the bots, gives them work and tells you how it goes.</p>
          <p>They run on the computer, also while DevCat is closed there. You get a notification when one writes to you.</p>
        </div>
      </Card>
      <Section>For which project?</Section>
      {focus.projects.map((p) => (
        <Item key={p.id} icon={<span className="size-3 rounded-full" style={{ background: p.color ?? "var(--color-accent)" }} />} title={p.name}
          meta={p.folders?.length ? p.folders.map(basename).join(" · ") : "Needs a folder: set it on the computer"}
          onClick={p.folders?.length && !busy ? () => void open(p.id) : undefined} chevron={!!p.folders?.length} right={busy === p.id ? <Spinner /> : undefined} className={p.folders?.length ? undefined : "opacity-60"} />
      ))}
      <Note>A bot works in its project's folder. A project is made in DevCat on the computer: the project menu at the top left, then its code folder.</Note>
    </Screen>
  );
}

// ------------------------------------------------------------------ a project's last day

export function BotTeam({ projectId }: { projectId: string }) {
  const state = useBots((s) => s.state);
  const now = useMinute();
  const team = state?.bots.filter((b) => b.projectId === projectId) ?? [];
  const jobs = state?.jobs.filter((j) => team.some((b) => b.id === j.bot)) ?? [];
  return (
    <Screen title="Last 24 hours" sub={team[0] ? `${team[0].project} · ${summary(team)}` : undefined} className="space-y-2.5 p-3">
      <OfflineNote />
      <Today team={team} jobs={jobs} now={now} />
      <Together team={team} jobs={jobs} now={now} />
    </Screen>
  );
}

/** Who gave whom work in the last day. */
function Together({ team, jobs, now }: { team: Bot[]; jobs: Job[]; now: number }) {
  const list = links(jobs, team, now);
  const name = (id: string) => team.find((b) => b.id === id)?.name ?? "";
  if (!list.length) return null;
  return (
    <>
      <Section>Worked together, last 24 hours</Section>
      <Card>{list.map((l) => (
        <div key={l.a + l.b} className="flex items-center gap-2 py-1 text-[13px]">
          <span className="font-semibold">{name(l.a)}</span><span className={clsx("h-px flex-1", l.active ? "bg-accent" : "bg-line")} />
          <span className={clsx("text-[11.5px]", l.active ? "text-accent" : "text-muted")}>{l.active ? "now" : `${l.n} ${l.n === 1 ? "task" : "tasks"}`}</span>
          <span className={clsx("h-px flex-1", l.active ? "bg-accent" : "bg-line")} /><span className="font-semibold">{name(l.b)}</span>
        </div>
      ))}</Card>
    </>
  );
}

function Today({ team, jobs, now }: { team: Bot[]; jobs: Job[]; now: number }) {
  const recent = jobs.filter((j) => bar(j, now)).sort((a, b) => (b.startedAt ?? 0) - (a.startedAt ?? 0));
  const next = team.flatMap((b) => b.plans.filter((p) => p.enabled && p.nextMs).map((p) => ({ b, p, at: p.nextMs! }))).sort((a, b) => a.at - b.at).slice(0, 5);
  const name = (id: string) => team.find((b) => b.id === id)?.name ?? "";
  return (
    <>
      <Card>
        {team.map((b) => (
          <div key={b.id} className="flex h-8 items-center gap-2.5">
            <span className="w-16 shrink-0 truncate text-[12.5px]">{b.name}</span>
            <span className="relative h-full flex-1 border-b border-line/60">
              {jobs.filter((j) => j.bot === b.id).map((j) => { const x = bar(j, now); return x && <span key={j.id} className={clsx("absolute top-2 h-4 min-w-[3px] rounded-sm", j.state === "failed" ? "bg-danger" : j.state === "working" ? "bg-accent" : "bg-info")} style={{ left: `${x.left}%`, width: `calc(${x.width}% - 1px)` }} />; })}
            </span>
          </div>
        ))}
        <div className="flex gap-2.5 pt-1 text-[10.5px] text-faint"><span className="w-16 shrink-0" /><span className="flex flex-1 justify-between">{[0, 1, 2, 3, 4].map((i) => <span key={i}>{i === 4 ? "now" : hm(now - DAY + (i * DAY) / 4)}</span>)}</span></div>
      </Card>
      {next.length > 0 && <Section>Next by the clock</Section>}
      {next.map(({ b, p, at }) => <Item key={b.id + p.id} icon={<Clock className="size-4" />} title={p.text} meta={`${b.name} · ${whenNext(at, now)}`} />)}
      {recent.length > 0 && <Section>Tasks</Section>}
      {recent.map((j) => (
        <Item key={j.id} title={j.title} meta={<>{name(j.bot)} · {hm(j.startedAt!)}, {duration((j.finishedAt ?? now) - j.startedAt!)}{j.state === "failed" ? <span className="text-danger"> · didn't work out</span> : j.state === "working" ? <span className="text-accent"> · working</span> : ""}</>}
          chevron onClick={() => nav.push({ s: "botjob", botId: j.bot, job: j.id })} />
      ))}
      {recent.length === 0 && <Empty title="Nothing in the last 24 hours" />}
    </>
  );
}

// ------------------------------------------------------------------ notifications

function BellButton({ onClick }: { onClick: () => void }) {
  const tell = useBots((s) => s.state?.settings.notify);
  return <IconBtn label="Notifications of your bots" onClick={onClick}>{tell === "off" ? <BellOff className="size-5" /> : <Bell className="size-5" />}</IconBtn>;
}

const HINT: Record<Tell, string> = { all: "Everything a bot writes in its chat", needs: "Questions, and what waits for your yes", off: "No notifications of bots" };
/** One choice of the three (`none`: a first row that leaves it to the setting for all). */
function Choices({ value, none, onPick }: { value: Tell | undefined; none?: string; onPick: (t: Tell | null) => void }) {
  const readonly = useReadonly();
  const row = (on: boolean, title: string, hint: string, pick: Tell | null) => (
    <Item key={title} title={title} meta={hint} onClick={readonly ? undefined : () => onPick(pick)} right={on ? <Check className="size-5 shrink-0 text-accent" /> : undefined} className={on ? "!border-accent/60" : undefined} />
  );
  return <div className="space-y-1.5">{none && row(!value, "As for all bots", none, null)}{TELL.map(([v, l]) => row(value === v, l, HINT[v], v))}</div>;
}

export function NotifySheet({ open, onClose }: { open: boolean; onClose: () => void }) {
  const s = useBots((x) => x.state?.settings);
  return (
    <Sheet open={open} onClose={onClose} title="Notifications of your bots">
      <Choices value={s?.notify} onPick={(t) => { if (t) void tried(() => bots.notify({ notify: t })).then(() => loadBots()); }} />
      <Note>For every phone paired with this computer. A single bot can have its own: open its chat, then <b>About</b>.</Note>
      <Reminders all />
    </Sheet>
  );
}

/** What waits for an answer is said again on Telegram: how often, and when. For one bot, or (`all`) for every
 *  bot that is linked there. */
function Reminders({ bot, all }: { bot?: Bot; all?: boolean }) {
  const every = useBots((s) => s.state?.bots);
  const can = useBots((s) => s.cancels);
  const readonly = useReadonly();
  const list = (bot ? [bot] : every ?? []).filter((b) => b.telegram.enabled && b.telegram.linked !== false && b.telegram.username);
  const now = list[0]?.telegram.remind ?? REMIND;
  const [r, setR] = useState(now);
  const as = JSON.stringify(now);
  useEffect(() => setR(JSON.parse(as) as Remind), [as]);
  const title = <Section>Reminders on Telegram</Section>;
  if (!can) return <>{title}<Note>Update DevCat on the computer to get reminders for what waits for your answer.</Note></>;
  if (!list.length) return <>{title}<Note>{all ? "None of your bots is" : "This bot isn't"} linked with Telegram yet. Set it up on the computer: the bot's page → Settings → Telegram.</Note></>;
  const set = (p: Partial<Remind>) => {
    const next = { ...r, ...p };
    setR(next);
    void tried(async () => { for (const b of list) await bots.remind(b.id, next); }).then((ok) => { if (!ok) setR(now); void loadBots(); });
  };
  const hours = (p: Partial<Remind["hours"]>) => set({ hours: { ...r.hours, ...p } });
  const always = !r.hours.from && !r.hours.to;
  const on = (d: number) => !r.hours.days.length || r.hours.days.includes(d);
  const day = (d: number) => { const was = r.hours.days.length ? r.hours.days : [1, 2, 3, 4, 5, 6, 7]; const next = on(d) ? was.filter((x) => x !== d) : [...was, d].sort(); if (next.length) hours({ days: next.length === 7 ? [] : next }); };
  const mixed = list.some((b) => JSON.stringify(b.telegram.remind) !== as);
  const mute = list.filter((b) => b.telegram.sendQuestions === false);
  return (
    <>
      {title}
      <Card>
        <div className="flex items-center gap-3"><span className="min-w-0 flex-1"><span className="block font-semibold">Remind me until I answer</span><span className="block text-[11.5px] text-muted">{remindText(r)}</span></span><Toggle on={r.on} disabled={readonly} onChange={(v) => set({ on: v })} /></div>
        {r.on && !readonly && (
          <div className="mt-3 space-y-3 border-t border-line pt-3">
            <div className="space-y-1.5"><div className="text-[11.5px] text-muted">Every</div>
              <div className="flex flex-wrap gap-1.5" role="radiogroup" aria-label="How often">{[...new Set([...REMIND_MINUTES, r.minutes])].sort((a, b) => a - b).map((m) => <Chip key={m} on={m === r.minutes} onClick={() => set({ minutes: m })}>{m < 60 ? `${m} min` : `${m / 60} h`}</Chip>)}</div></div>
            <div className="space-y-1.5"><div className="text-[11.5px] text-muted">When</div>
              <div className="flex gap-1.5"><Chip on={always} onClick={() => hours({ from: "", to: "" })}>Day and night</Chip><Chip on={!always} onClick={() => { if (always) hours({ from: "08:00", to: "22:00" }); }}>Between two times</Chip></div>
              {!always && <div className="flex items-center gap-2 text-[13px] text-muted"><Input type="time" aria-label="From" value={r.hours.from} onChange={(e) => { if (e.target.value) hours({ from: e.target.value }); }} /><span>to</span><Input type="time" aria-label="To" value={r.hours.to} onChange={(e) => { if (e.target.value) hours({ to: e.target.value }); }} /></div>}
              <div className="flex gap-1">{DAYS.map((d, i) => <Chip key={d} small on={on(i + 1)} onClick={() => day(i + 1)}>{d}</Chip>)}</div></div>
          </div>
        )}
      </Card>
      {mixed && <Note>Your bots have different reminders now. A change here is for all of them.</Note>}
      {mute.length > 0 && <Note><b>{mute.map((b) => b.name).join(", ")}</b> sends no questions to Telegram, so no reminders either. That's set on the computer.</Note>}
    </>
  );
}
function Chip({ on, small, onClick, children }: { on: boolean; small?: boolean; onClick: () => void; children: ReactNode }) {
  return <button aria-pressed={on} onClick={onClick} className={clsx("rounded-full border text-[12.5px]", small ? "min-w-0 flex-1 py-1.5" : "px-3 py-1.5", on ? "border-accent bg-accent/10 font-semibold text-accent" : "border-line text-muted active:bg-hover")}>{children}</button>;
}

// ------------------------------------------------------------------ what waits for an answer

type Tab = "chat" | "review";
/** Which tab of a chat shows, and at which entry. A link says what it wants, but a card that was answered
 *  meanwhile is in the chat. `there`: the entry, as the chat has it. */
function useTab(item: string | undefined, want: Tab | undefined, list: Waiting[], there: Entry | undefined) {
  const [at, setAt] = useState<{ tab: Tab; item?: string }>({ tab: want ?? "chat", item });
  const key = `${item ?? ""}/${want ?? ""}`;
  const settled = useRef<string>(undefined);
  useEffect(() => {
    if (settled.current === key) return;
    const waits = list.some((w) => w.item.id === item);
    if (!item || waits || there) settled.current = key;
    setAt({ tab: waits ? "review" : there && there.state !== "open" ? "chat" : want ?? "chat", item });
  }, [key, item, want, list, there]);
  return { ...at, go: (tab: Tab, item?: string) => { settled.current = key; setAt({ tab, item }); } };
}

const Tabs = ({ tab, n, onTab }: { tab: Tab; n: number; onTab: (t: Tab) => void }) => (
  <div className="flex shrink-0 border-b border-line px-3" role="tablist">
    {(["chat", "review"] as const).map((t) => (
      <button key={t} role="tab" aria-selected={t === tab} onClick={() => onTab(t)} className={clsx("-mb-px flex flex-1 items-center justify-center gap-1.5 border-b-2 py-2.5 text-[13.5px]", t === tab ? "border-accent font-semibold text-fg" : "border-transparent text-muted")}>
        {t === "chat" ? "Chat" : "Needs review"}{t === "review" && n > 0 && <span className="min-w-5 rounded-full bg-warn px-1.5 text-center text-[11px] leading-5 font-bold text-accent-fg">{n}</span>}
      </button>
    ))}
  </div>
);

/** The cards of one chat that wait for the user, to answer one after the other. `topic`: this is a topic's. */
function Review({ list, item, topic, onShow }: { list: Waiting[]; item?: string; topic?: boolean; onShow: (item: string) => void }) {
  const waiting = useBots((s) => s.waiting);
  const all = useBots((s) => s.state?.bots) ?? [];
  const can = useBots((s) => s.cancels);
  const topics = useTopics();
  const readonly = useReadonly();
  const now = useMinute();
  const [clearing, setClearing] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const there = list.some((w) => w.item.id === item);
  useEffect(() => { if (item && there) box.current?.querySelector(`[data-entry="${CSS.escape(item)}"]`)?.scrollIntoView({ block: "start" }); }, [item, there]);
  const rest = waiting.filter((w) => !list.includes(w));
  const next = rest[0];
  const nextBot = next && all.find((b) => b.id === next.bot);
  return (
    <div ref={box} className="min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain p-3">
      {list.length === 0 && <Empty icon={<Check className="size-8 text-ok" />} title="Nothing waits for you here">What needs your yes or an answer shows here until you give it.</Empty>}
      {list.map((w) => {
        const bot = all.find((b) => b.id === w.bot);
        const room = topic ? undefined : topics.find((r) => r.parts.some((p) => p.id === w.topic));
        return bot && (
          <div key={w.item.id} data-entry={w.item.id} className="scroll-mt-2 space-y-1.5">
            <div className="flex items-center gap-1.5 text-[12px] text-muted"><BotIcon className="size-3.5 shrink-0 text-accent" /><span className="min-w-0 flex-1 truncate">{bot.admin ? "Admin" : bot.name}{room && ` in ${room.name}`} · waits {since(w.item.at, now) === "now" ? "since now" : since(w.item.at, now)}</span>
              <button className="shrink-0 py-0.5 font-semibold text-accent" onClick={() => (room ? nav.push({ s: "botroom", topic: w.topic!, item: w.item.id, botId: w.bot }) : onShow(w.item.id))}>{room ? "Open the topic" : "Show in chat"}</button></div>
            <CardOf bot={bot} item={w.item} readonly={readonly} />
          </div>
        );
      })}
      {can && !readonly && list.length > 0 && <Note><b>Cancel</b> sets a request aside: nothing is done, and the bot doesn't start work because of it.</Note>}
      {can && !readonly && list.length > 1 && <Btn size="sm" variant="ghost" block className="text-danger" onClick={() => setClearing(true)}><Ban className="size-4" />Cancel all {list.length}</Btn>}
      {next && nextBot && <Item icon={<ShieldQuestion className="size-4 text-warn" />} title={`Next: ${nextBot.admin ? "Admin" : nextBot.name}`} meta={`${rest.length} more ${rest.length === 1 ? "waits" : "wait"} for you · ${cardLine(next.item).text}`} chevron onClick={() => nav.replace(reviewOf(next))} />}
      <Confirm open={clearing} title={`Cancel all ${list.length}?`} confirm="Cancel them" onCancel={() => setClearing(false)}
        onConfirm={() => { setClearing(false); void tried(async () => { for (const w of list) await bots.answer(w.bot, w.item.id, { decision: "cancel" }); }, "Cancelled: nothing is done").then(look); }}>Nothing of it is done. The bots are told that these aren't needed.</Confirm>
    </div>
  );
}

// ------------------------------------------------------------------ one bot's chat

const day = (ms: number) => new Date(ms).toDateString();
const dayLabel = (ms: number) => (day(ms) === day(Date.now()) ? "Today" : day(ms) === day(Date.now() - DAY) ? "Yesterday" : new Date(ms).toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" }));

/** Go to one entry of a chat (from a notification or a link), once it's loaded; it's marked for a moment. */
function useEntryAt(item: string | undefined, have: string[] | null, more: boolean, older: () => Promise<void>, at: { inner: { current: HTMLDivElement | null }; hold: () => void }): string | undefined {
  const [marked, setMarked] = useState<string>();
  const left = useRef(4);
  const done = useRef<string>(undefined);
  useEffect(() => {
    if (!item || !have || done.current === item) return;
    if (have.includes(item)) {
      done.current = item;
      at.hold();
      // (the chat's own move to its end is told a frame later, and would count as the user being there)
      requestAnimationFrame(() => { at.hold(); at.inner.current?.querySelector(`[data-entry="${CSS.escape(item)}"]`)?.scrollIntoView({ block: "center" }); });
      setMarked(item);
      setTimeout(() => setMarked(undefined), 2500);
    } else if (more && left.current > 0) {
      left.current--;
      void older();
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [item, have?.length, more]);
  return marked;
}
const MARKED = "-mx-1.5 rounded-xl px-1.5 py-1 ring-2 ring-accent/60";

export function BotChat({ botId, item, tab }: { botId: string; item?: string; tab?: "review" }) {
  const bot = useBot(botId);
  const chat = useBots((s) => s.chats[botId]);
  const live = useBots((s) => s.live[botId]);
  const loaded = useBots((s) => !!s.state);
  const waiting = useBots((s) => s.waiting);
  useEffect(() => showChat(botId), [botId]);
  const list = useMemo(() => waitingIn(waiting, { bot: botId }), [waiting, botId]);
  const at = useTab(item, tab, list, chat?.items.find((i) => i.id === item));
  if (!bot) return <Screen title="Bot">{loaded ? <Empty icon={<BotIcon className="size-8" />} title="This bot isn't there any more" /> : <Loading />}</Screen>;
  return (
    <Screen title={bot.admin ? "Admin" : bot.name} sub={<span className="flex items-center gap-1.5"><Dot status={bot.status} /><span className="truncate">{bot.project} · {statusText({ ...bot, doing: live?.doing || bot.doing })}</span></span>}
      right={<IconBtn label="About this bot" onClick={() => nav.push({ s: "botabout", botId })}><Info className="size-5" /></IconBtn>} scroll={false} className="relative">
      <Tabs tab={at.tab} n={list.length} onTab={at.go} />
      <OfflineNote className="m-2" />
      {at.tab === "review" ? <Review list={list} item={at.item} onShow={(i) => at.go("chat", i)} /> : <BotTalk bot={bot} item={at.item} onReview={(i) => at.go("review", i)} />}
    </Screen>
  );
}

function BotTalk({ bot, item, onReview }: { bot: Bot; item?: string; onReview: (item: string) => void }) {
  const botId = bot.id;
  const chat = useBots((s) => s.chats[botId]);
  const live = useBots((s) => s.live[botId]);
  const readonly = useReadonly();
  const topics = useTopics();
  const items = useMemo(() => withoutQuiet(chat?.items ?? [], bot.job), [chat?.items, bot.job]);
  const last = items[items.length - 1];
  const { scroller, inner, up: away, toEnd, hold, onScroll } = useFollow([items.length, last?.state, live, bot.status]);
  const marked = useEntryAt(item, chat ? items.map((i) => i.id) : null, !!chat?.more, () => loadChat(botId, true), { inner, hold });
  // (a page that was nearly all "nothing new" shows next to nothing: the one before it too, a few times)
  const tries = useRef(4);
  const few = !!chat?.more && items.length < 8;
  useEffect(() => { if (few && tries.current-- > 0) void loadChat(botId, true); }, [few, botId, chat?.items.length]);
  const working = !!bot.job && (bot.status === "working" || bot.status === "asks");
  const card = waitsAt(bot, items);
  // the first page again after a longer look back would jump: more is only read on a tap
  const older = async () => {
    const el = scroller.current;
    const from = el ? el.scrollHeight - el.scrollTop : 0;
    hold();
    await loadChat(botId, true);
    requestAnimationFrame(() => { if (el) el.scrollTop = el.scrollHeight - from; });
  };
  return (
    <>
      <div className="relative min-h-0 flex-1">
        <div ref={scroller} className="h-full overflow-y-auto overscroll-contain px-3 py-3" onScroll={onScroll}>
          <div ref={inner} className="flex flex-col gap-3">
            {chat?.more && <Btn size="sm" variant="ghost" className="self-center" onClick={() => void older()}>Earlier messages</Btn>}
            {!chat ? <Loading /> : items.length === 0 ? <Welcome bot={bot} /> : items.map((i, n) => {
              // (asked in a topic: answered there, not here once more)
              const room = i.state === "open" && i.data?.topic ? topics.find((r) => r.parts.some((p) => p.id === i.data.topic)) : undefined;
              return (
                <div key={i.id} data-entry={i.id} className={clsx("flex flex-col gap-3", marked === i.id && MARKED)}>
                  {(n === 0 || day(items[n - 1].at) !== day(i.at)) && <div className="self-center text-[11px] text-faint">{dayLabel(i.at)}</div>}
                  {room ? <Item icon={<Users className="size-4 text-accent" />} title={`Asked in ${room.name}`} meta={cardLine(i).text} chevron onClick={() => nav.push(reviewOf({ bot: botId, topic: i.data.topic, item: i }))} />
                    : <EntryView item={i} bot={bot} readonly={readonly} last={items[n + 1]?.job !== i.job && i.job !== bot.job} />}
                </div>
              );
            })}
            {working && <Working bot={bot} readonly={readonly} />}
          </div>
        </div>
        {away && <button onClick={toEnd} className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1 rounded-full border border-line bg-raised/95 px-3 py-1.5 text-[12.5px] font-semibold shadow-lg active:bg-hover"><ArrowDown className="size-3.5" />Latest</button>}
      </div>
      {card && (bot.queued > 0 || away) && (
        <button onClick={() => onReview(card.id)} className="flex items-center gap-2 border-t border-warn/50 bg-warn/[0.07] px-3 py-2.5 text-left text-[13px] active:bg-hover">
          <ShieldQuestion className="size-4 shrink-0 text-warn" /><span className="min-w-0 flex-1">{waitsText(bot)}</span><span className="shrink-0 font-semibold text-accent">Review</span>
        </button>
      )}
      {readonly ? <div className="border-t border-line p-3 text-center text-[12px] text-faint">This phone can only watch. Give it full access on the computer to talk to bots.</div>
        : bot.status === "elsewhere" ? <div className="border-t border-line p-3 text-center text-[12px] text-faint">{bot.name} still runs in its old program. Move it to DevCat on the computer to talk to it here.</div>
          : <Composer bot={bot} first={!!chat && items.length < 3} onSent={toEnd} />}
    </>
  );
}

function Welcome({ bot }: { bot: Bot }) {
  return (
    <div className="flex flex-col items-center gap-2 px-3 pt-[6vh] pb-4 text-center">
      <div className="flex size-11 items-center justify-center rounded-xl bg-accent/15 text-accent"><BotIcon className="size-6" /></div>
      <h2 className="text-[17px] font-semibold">{bot.admin ? `The Admin of ${bot.project}` : bot.name}</h2>
      <p className="text-[13px] text-muted">{bot.admin ? "Tell me in your own words what you need. I make the bots, give each task to the right one, and tell you how it goes." : bot.role || "Tell it what to do."}</p>
      {bot.admin && (
        <div className="mt-2 space-y-1.5 rounded-xl border border-line bg-raised p-3 text-left text-[12.5px] text-muted [&_b]:text-fg">
          <p><b>One job.</b> "Reviews our pull requests", not "helps with everything".</p>
          <p><b>A way to tell it's done.</b> Tests pass, a report every Monday.</p>
          <p><b>Clear limits.</b> What it does by itself, what it asks you first, what it never does.</p>
        </div>
      )}
    </div>
  );
}

/** What a bot does now. `named`: among others, with its name. */
function Working({ bot, readonly, named }: { bot: Bot; readonly: boolean; named?: boolean }) {
  const live = useBots((s) => s.live[bot.id]);
  const writing = live?.writing || bot.writing;
  const agents = live?.agents ?? bot.agents ?? [];
  const details = () => nav.push({ s: "botjob", botId: bot.id, job: bot.job! });
  return (
    <div className="flex items-start gap-2.5 text-[13px] text-muted">
      <Spinner className="mt-0.5 size-4 shrink-0 text-accent" />
      <div className="min-w-0 flex-1">
        <div className="truncate">{named && <b className="font-semibold text-fg">{bot.name} </b>}{bot.status === "asks" ? "Waiting for your answer" : plainTool(live?.doing || bot.doing || "") || "Working"}</div>
        {agents.length > 0 && <button className="flex items-start gap-1 py-0.5 text-left text-[12px] text-info" onClick={details}><BotIcon className="mt-0.5 size-3.5 shrink-0" /><span className="line-clamp-2">{agentsText(agents)}</span></button>}
        {writing && <div className="line-clamp-2 text-[12px] text-faint">{writing.slice(-220)}</div>}
      </div>
      <button className="flex items-center gap-1 px-1 py-0.5 text-[12.5px] active:text-fg" onClick={details}><ListTree className="size-4" />Details</button>
      {!readonly && <button aria-label={`Stop ${bot.name}`} className="px-1.5 py-1 active:text-danger" onClick={() => void tried(() => bots.stop(bot.id)).then(look)}><Square className="size-3.5" /></button>}
    </div>
  );
}

const VIA: Record<string, string> = { phone: "", app: "from the computer", telegram: "from Telegram", computer: "from another computer", user: "from another computer" };

function EntryView({ item: i, bot, readonly, last, group }: { item: Entry; bot: Bot; readonly: boolean; last: boolean; /** In a group chat: who says it, and to whom. */ group?: { first: boolean; to?: string } }) {
  if (i.kind === "notice") return <div className="selectable self-center text-center text-[12px] text-faint">{group && `${bot.name}: `}{i.text}</div>;
  if (byUser(i)) return (
    <div className="flex max-w-[85%] flex-col items-end gap-1 self-end">
      <div className="selectable rounded-2xl rounded-br-sm bg-hover px-3.5 py-2 text-[14px] break-words whitespace-pre-wrap">{i.text}
        {i.data?.handed && <span className="mt-1 flex items-center gap-1 text-[12px] text-muted"><MessageSquareShare className="size-3 shrink-0" />{i.data.handed.agent}{i.data.handed.title && `: ${i.data.handed.title}`}</span>}
        {i.data?.attached?.map((f: string) => <span key={f} className="mt-1 flex items-center gap-1 text-[12px] text-muted"><Paperclip className="size-3" />{basename(f)}</span>)}
      </div>
      {group && <span className="text-[11px] text-faint">to {group.to || bot.name}</span>}
      {VIA[i.from.via] && <span className="text-[11px] text-faint">{VIA[i.from.via]} · {hm(i.at)}</span>}
    </div>
  );
  const wrote = toNames(i);
  return (
    <div className="flex flex-col gap-1.5">
      {(wrote || (group?.first && i.kind !== "task" && !i.data?.about)) && <div className="flex items-center gap-1.5 text-[12px] text-muted"><BotIcon className="size-3.5 shrink-0 text-accent" />{i.from.name || bot.name}{wrote && <span className="truncate text-faint">to {wrote}</span>}</div>}
      {i.data?.about && <div className="truncate text-[12px] text-faint">{i.from.name || bot.name} answered on “{i.data.about}”</div>}
      {i.kind === "text" ? <Markdown text={i.text} cwd={bot.folder} />
        : i.kind === "say" ? <div className="selectable text-[14px] whitespace-pre-wrap text-muted">{i.text}</div>
        : i.kind === "file" ? <FileView bot={bot.id} item={i} />
        : i.kind === "task" ? <Task item={i} bot={bot} />
        : i.kind === "problem" ? <div className="selectable flex items-start gap-2 rounded-xl border border-danger/40 bg-danger/10 px-3 py-2 text-[13.5px]"><TriangleAlert className="mt-0.5 size-4 shrink-0 text-danger" /><span className="min-w-0 break-words whitespace-pre-wrap">{i.text}</span></div>
        : <CardOf bot={bot} item={i} readonly={readonly} />}
      {last && i.job && <button className="flex items-center gap-1 self-start py-0.5 text-[11.5px] text-faint active:text-fg" onClick={() => nav.push({ s: "botjob", botId: bot.id, job: i.job })}><ListTree className="size-3.5" />Details · {hm(i.at)}</button>}
    </div>
  );
}

function Task({ item: i, bot }: { item: Entry; bot: Bot }) {
  const [open, setOpen] = useState(false);
  const h = i.data?.handover;
  const to = i.data?.to;
  const head = to ? `Asked ${to}${i.data.computer ? ` (on ${i.data.computer})` : ""}` : i.from.kind === "schedule" ? "It's time for" : `${agentName(i.from.name) || "Someone"} gave ${bot.name} a task`;
  return (
    <Card onClick={h ? () => setOpen(!open) : undefined}>
      <div className="flex items-center gap-2.5">
        {to ? <ArrowUpRight className="size-4 shrink-0 text-info" /> : i.from.kind === "schedule" ? <Clock className="size-4 shrink-0 text-muted" /> : <Play className="size-4 shrink-0 text-accent" />}
        <span className="min-w-0 flex-1"><span className="block text-[11.5px] text-muted">{head}</span><span className={clsx("block text-[13.5px]", !open && "line-clamp-2")}>{i.text}</span></span>
        {h && <ChevronRight className={clsx("size-4 shrink-0 text-faint", open && "rotate-90")} />}
      </div>
      {open && h && <dl className="mt-2 space-y-1.5 border-t border-line pt-2 text-[12.5px]">{([["Done already", h.done], ["Left to do", h.left], ["Finished when", h.finishedWhen], ["Branch", h.branch]] as const).filter(([, v]) => v).map(([k, v]) => <div key={k}><dt className="text-[11px] text-muted">{k}</dt><dd className="break-words whitespace-pre-wrap">{v}</dd></div>)}</dl>}
    </Card>
  );
}

// ------------------------------------------------------------------ a topic's group chat

/** What a topic's bots and the user say to each other, in one place, with the bots' cards to answer. */
export function BotRoom({ topic, item, botId, tab }: { topic: string; item?: string; botId?: string; tab?: "review" }) {
  const state = useBots((s) => s.state);
  const page = useBots((s) => s.rooms[topic]);
  const readonly = useReadonly();
  const room = useTopics().find((r) => r.parts.some((p) => p.id === topic));
  useEffect(() => { void loadRoom(topic); return () => leaveRoom(topic); }, [topic]);
  const items = useMemo(() => (page ? talk([{ computer: "", ...page }]) : []), [page]);
  const botOf = (id: string) => state?.bots.find((b) => b.id === id);
  const team = (room?.members ?? []).flatMap((m) => { const b = m.id ? botOf(m.id) : undefined; return b ? [b] : []; });
  const working = team.filter((b) => b.job && room!.jobs.includes(`/${b.job}`) && (b.status === "working" || b.status === "asks"));
  const waiting = useBots((s) => s.waiting);
  const list = useMemo(() => waitingIn(waiting, { topic }), [waiting, topic]);
  const at = useTab(item, tab, list, page?.items.find((x) => x.item.id === item)?.item);
  const [editing, setEditing] = useState(false);
  const [deleting, setDeleting] = useState(false);
  if (!room) return <Screen title="Topic">{state ? <Empty icon={<Users className="size-8" />} title="This topic isn't there any more">{botId && <Btn className="mt-3" onClick={() => { nav.back(); nav.push({ s: "botchat", botId, item }); }}>Open the bot's own chat</Btn>}</Empty> : <Loading />}</Screen>;
  const projectId = state?.topics?.find((t) => t.id === topic)?.projectId ?? "";
  return (
    <Screen title={room.name} sub={`${room.members.map((m) => m.name).join(", ")} · ${room.project}`} scroll={false} className="relative"
      right={!readonly && <IconBtn label="Name, purpose and bots" onClick={() => setEditing(true)}><Pencil className="size-5" /></IconBtn>}>
      <TopicSheet open={editing} project={room.project} projectId={projectId} room={room} onClose={() => setEditing(false)} onDelete={() => { setEditing(false); setDeleting(true); }} />
      <Confirm open={deleting} danger title={`Delete ${room.name}?`} confirm="Delete" onCancel={() => setDeleting(false)}
        onConfirm={() => { setDeleting(false); void tried(() => bots.topicDelete(topic), `${room.name} is deleted`).then((ok) => { void loadBots(); if (ok) nav.back(); }); }}>The group chat goes. What was said stays in each bot's own chat, and work that goes on isn't stopped.</Confirm>
      <Tabs tab={at.tab} n={list.length} onTab={at.go} />
      <OfflineNote className="m-2" />
      {at.tab === "review" ? <Review topic list={list} item={at.item} onShow={(i) => at.go("chat", i)} /> : <RoomTalk topic={topic} room={room} items={items} team={team} working={working} item={at.item} />}
    </Screen>
  );
}

function RoomTalk({ topic, room, items, team, working, item }: { topic: string; room: Room; items: RoomEntry[]; team: Bot[]; working: Bot[]; item?: string }) {
  const all = useBots((s) => s.state?.bots);
  const page = useBots((s) => s.rooms[topic]);
  const readonly = useReadonly();
  const botOf = (id: string) => all?.find((b) => b.id === id);
  const { scroller, inner, up: away, toEnd, hold, onScroll } = useFollow([items.length, items[items.length - 1]?.item.state, working.length]);
  // (one message to several bots is shown once: a notification may name another's copy of it)
  const at = items.find((x) => x.item.id === item) ?? items.find((x) => x.item.data?.msg && page?.items.some((y) => y.item.id === item && y.item.data?.msg === x.item.data.msg));
  const marked = useEntryAt(item && (at?.item.id ?? item), page ? items.map((x) => x.item.id) : null, !!page?.more, () => loadRoom(topic, true), { inner, hold });
  const names = (x: RoomEntry) => gotBy(x, (_, b) => botOf(b)?.name);
  const older = async () => {
    const el = scroller.current;
    const from = el ? el.scrollHeight - el.scrollTop : 0;
    hold();
    await loadRoom(topic, true);
    requestAnimationFrame(() => { if (el) el.scrollTop = el.scrollHeight - from; });
  };
  return (
    <>
      <div className="relative min-h-0 flex-1">
        <div ref={scroller} className="h-full overflow-y-auto overscroll-contain px-3 py-3" onScroll={onScroll}>
          <div ref={inner} className="flex flex-col gap-3">
            {page?.more && <Btn size="sm" variant="ghost" className="self-center" onClick={() => void older()}>Earlier messages</Btn>}
            {!page ? <Loading /> : page.error && !items.length ? <ErrorBox error={page.error} onRetry={() => void loadRoom(topic)} /> : items.length === 0 && <Empty title={room.about || "Nothing was said here yet"}>Write to one of the bots, or to all. What they say to each other about this shows here too.</Empty>}
            {items.map((x, n) => {
              const bot = botOf(x.bot);
              const prev = items[n - 1];
              return bot && (
                <div key={x.item.id} data-entry={x.item.id} className={clsx("flex flex-col gap-3", marked === x.item.id && MARKED)}>
                  {(!prev || day(prev.item.at) !== day(x.item.at)) && <div className="self-center text-[11px] text-faint">{dayLabel(x.item.at)}</div>}
                  <EntryView item={x.item} bot={bot} readonly={readonly} group={{ to: names(x), first: !prev || prev.item.kind === "task" || prev.item.from.name !== x.item.from.name }}
                    last={!!x.item.job && x.item.job !== bot.job && !items.slice(n + 1).some((y) => y.item.job === x.item.job && y.bot === x.bot)} />
                </div>
              );
            })}
            {working.map((b) => <Working key={b.id} named bot={b} readonly={readonly} />)}
          </div>
        </div>
        {away && <button onClick={toEnd} className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1 rounded-full border border-line bg-raised/95 px-3 py-1.5 text-[12.5px] font-semibold shadow-lg active:bg-hover"><ArrowDown className="size-3.5" />Latest</button>}
      </div>
      {readonly ? <div className="border-t border-line p-3 text-center text-[12px] text-faint">This phone can only watch. Give it full access on the computer to talk to bots.</div>
        : team[0] && <Composer bot={team[0]} first={false} onSent={toEnd} room={{ id: topic, name: room.name, team, members: room.members }} />}
    </>
  );
}

// ------------------------------------------------------------------ handing a chat to a bot

/** A session's conversation as text, as the computer gives it to a device (secrets hidden there). */
export const conversationOf = (cwd: string, kind: string, sessionId: string, providerId: string | null = null) => () => host<AiConversation>("ai_conversation", { cwd, kind, sessionId, providerId });

/** "Hand over to a bot": a chat with any agent goes to one of the bots, which goes on from there. */
export function HandOverSheet({ open, onClose, ...p }: { open: boolean; onClose: () => void; agent: string; title: string; cwd: string; branch?: string | null; /** The chat's text, without secrets. */ load: () => Promise<AiConversation> }) {
  return <Sheet open={open} onClose={onClose} title="Hand over to a bot">{open && <HandOver {...p} onDone={onClose} />}</Sheet>;
}
function HandOver({ agent, title, cwd, branch, load, onDone }: { agent: string; title: string; cwd: string; branch?: string | null; load: () => Promise<AiConversation>; onDone: () => void }) {
  const all = useBots((s) => s.state?.bots);
  const focus = useFocus();
  const chat = useLoad(load, []);
  const [picked, setPicked] = useState("");
  const [task, setTask] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => { void loadBots(); void loadFocus(); }, []);
  // the folder's project first, its Admin before the others: it knows who fits
  const own = focus.projects.filter((p) => p.folders?.some((f) => cwd === f || cwd.startsWith(`${f.replace(/[\\/]+$/, "")}${f.includes("\\") ? "\\" : "/"}`))).map((p) => p.id);
  const list = (all ?? []).filter((b) => b.status !== "elsewhere").sort((a, b) => Number(own.includes(b.projectId)) - Number(own.includes(a.projectId)) || a.project.localeCompare(b.project) || Number(b.admin) - Number(a.admin) || a.name.localeCompare(b.name));
  const to = list.find((b) => b.id === picked) ?? list[0];
  const send = async () => {
    if (!chat.data || !to) return;
    setBusy(true);
    const md = chat.data.markdown;
    const ok = await tried(() => bots.handOver(to.id, { task: task.trim(), agent, title: chatTitle(md) || title, folder: cwd, branch: branch ?? "", elsewhere: "", conversation: md.slice(-HAND_MAX) }), `${to.name} has it`);
    setBusy(false);
    if (ok) { onDone(); void loadBots(); nav.push({ s: "botchat", botId: to.id }); }
  };
  if (all && !list.length) return <><div className="text-[13.5px] text-muted">You have no bots yet.</div><Btn block variant="primary" onClick={() => { onDone(); nav.push({ s: "botstart" }); }}>Make the first one</Btn></>;
  return (
    <>
      {chat.error ? <ErrorBox error={chat.error} onRetry={chat.reload} /> : <div className="text-[12.5px] text-muted">{chat.data ? `${chatTitle(chat.data.markdown) || title || "This chat"} · ${agent} · ${chat.data.messages} message${chat.data.messages === 1 ? "" : "s"}` : "Reading the chat…"}</div>}
      <div className="max-h-[34vh] space-y-1.5 overflow-y-auto" role="radiogroup" aria-label="Which bot">
        {!all ? <Loading /> : list.map((b) => (
          <button key={b.id} role="radio" aria-checked={b.id === to?.id} onClick={() => setPicked(b.id)} className={clsx("flex w-full items-center gap-3 rounded-xl border bg-raised px-3 py-2 text-left active:bg-hover", b.id === to?.id ? "border-accent" : "border-line")}>
            <Dot status={b.status} /><span className="min-w-0 flex-1"><span className="block truncate font-semibold">{b.name}</span><span className="block truncate text-[11.5px] text-muted">{b.admin ? "Gives it to the right bot" : b.role || statusText(b)} · {b.project}</span></span>{b.id === to?.id && <Check className="size-4 shrink-0 text-accent" />}
          </button>
        ))}
      </div>
      <TextArea rows={3} value={task} placeholder="What should it do? Leave it empty and it goes on from where the chat stops." onChange={(e) => setTask(e.target.value)} />
      <div className="text-[12px] text-faint">It gets the chat's text, with secrets hidden, and works on the files as they are now: stop this chat first if it still changes them.</div>
      <Btn block variant="primary" disabled={!chat.data || !to} loading={busy} onClick={() => void send()}>Hand over{to ? ` to ${to.name}` : ""}</Btn>
    </>
  );
}

// ------------------------------------------------------------------ files

const files = new Map<string, Promise<string>>();
/** A chat's file, read once while the app runs. */
function fileOf(bot: string, file: string): Promise<string> {
  const key = `${useApp.getState().current}/${bot}/${file}`;
  let p = files.get(key);
  if (!p) {
    p = bots.file(bot, file).then((r) => r.data);
    p.catch(() => files.delete(key));
    files.set(key, p);
    // (pictures are large: only the newest stay)
    if (files.size > 24) files.delete(files.keys().next().value!);
  }
  return p;
}
const MIME: Record<string, string> = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp" };

function FileView({ bot, item: i }: { bot: string; item: Entry }) {
  const d = i.data as { file: string; name: string; size: number; image: boolean };
  const [src, setSrc] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [big, setBig] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!d.image) return;
    let on = true;
    fileOf(bot, d.file).then((x) => { if (on) setSrc(`data:${MIME[d.name.split(".").pop()?.toLowerCase() ?? ""] ?? "image/png"};base64,${x}`); }, (e) => { if (on) setError(errMsg(e)); });
    return () => { on = false; };
  }, [bot, d.file, d.image, d.name]);
  const open = async () => { setBusy(true); await tried(async () => openData(d.name, await fileOf(bot, d.file))); setBusy(false); };
  return (
    <div className="flex flex-col gap-1.5">
      {i.text && <div className="selectable text-[14px] whitespace-pre-wrap">{i.text}</div>}
      {d.image ? (
        <button aria-label={`Open ${d.name}`} onClick={() => src && setBig(true)} className="w-fit max-w-full overflow-hidden rounded-xl border border-line bg-raised">
          {src ? <img src={src} alt={i.text || d.name} className="max-h-72 max-w-full object-contain" /> : <span className="flex h-32 w-56 items-center justify-center px-3 text-[12px] text-faint">{error ?? <Spinner />}</span>}
        </button>
      ) : (
        <Item icon={<FileText className={clsx("size-5", d.name.toLowerCase().endsWith(".pdf") && "text-danger")} />} title={d.name} meta={d.size > 1e6 ? `${(d.size / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(d.size / 1000))} KB`} right={busy ? <Spinner /> : undefined} chevron={!busy} onClick={() => { if (!busy) void open(); }} />
      )}
      {big && src && (
        <div role="dialog" aria-label={d.name} className="fixed inset-0 z-50 flex flex-col bg-black/95" style={{ paddingTop: "env(safe-area-inset-top)", paddingBottom: "env(safe-area-inset-bottom)" }}>
          <button aria-label="Close" onClick={() => setBig(false)} className="m-2 flex size-10 items-center justify-center self-end rounded-full bg-white/10 text-white"><X className="size-5" /></button>
          <div className="min-h-0 flex-1 overflow-auto" style={{ touchAction: "pan-x pan-y pinch-zoom" }}><img src={src} alt={i.text || d.name} className="mx-auto max-w-none min-w-full" /></div>
        </div>
      )}
    </div>
  );
}

// ------------------------------------------------------------------ writing to it

const ALL = "*";
const NONE: File[] = [];
const STARTERS = ["I need a bot that…", "What is everyone doing?"];
/** Who can be written to in a topic. No `bot`: it runs on another computer (`where`), and this one passes the message on. */
interface Person { key: string; name: string; admin: boolean; bot?: Bot; where: string }
/** `room`: a topic's group chat, where a message goes to the bot that is picked, or to those it mentions with an `@`. */
function Composer({ bot: own, first, onSent, room }: { bot: Bot; first: boolean; onSent: () => void; room?: { id: string; name: string; team: Bot[]; members: RoomMember[] } }) {
  const key = room ? `botroom:${room.id}` : `bot:${own.id}`;
  const [text, setText] = useKept(key, "");
  const [images, setImages] = useKept(`${key}:images`, NONE);
  const [to, setTo] = useState(own.id);
  const people = useMemo((): Person[] => (!room ? [{ key: own.id, name: own.name, admin: own.admin, bot: own, where: "" }] : [
    ...room.team.map((b) => ({ key: b.id, name: b.name, admin: b.admin, bot: b, where: "" })),
    ...room.members.filter((m) => !m.id && m.where).map((m) => ({ key: `${m.where}:${m.name}`, name: m.name, admin: false, where: m.where })),
  ]), [own, room?.team, room?.members]); // eslint-disable-line react-hooks/exhaustive-deps
  // (all the topic's bots at once. The Admin answers for all when it's asked itself)
  const crew = people.filter((p) => !p.admin);
  const everyone = to === ALL && crew.length > 1;
  const picked = everyone ? crew : [people.find((p) => p.key === to) ?? people[0]];
  const named = !!room && mentioned(text, [...people.map((p) => p.name), EVERYONE]).length > 0;
  const got = room ? toWhom(text, people, picked) : picked;
  const far = got.filter((p) => !p.bot);
  const passes = useBots((s) => !!s.state?.passes);
  const [busy, setBusy] = useState(false);
  const online = useApp((s) => s.conn[s.current ?? ""]?.state === "online");
  const picker = useRef<HTMLInputElement>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  const at = useMentions(text, setText, box, room ? people : null);
  useLayoutEffect(() => { const el = box.current; if (el) { el.style.height = "auto"; el.style.height = `${Math.min(el.scrollHeight, 160)}px`; } }, [text]);
  const send = async () => {
    if (!text.trim() && !images.length) return;
    if (far[0] && !passes) return toastErr(cantPass(far[0].name, far[0].where));
    if (far[0] && images.length) return toastErr(`${far[0].name} runs on ${far[0].where}: pictures can't go there from here`);
    setBusy(true);
    const ok = await tried(async () => {
      const paths: string[] = [];
      for (const f of images) paths.push(await uploadPasteImage(f));
      const all = got.length > 1 ? crypto.randomUUID() : undefined;
      // (who got it has it: only when nobody did it's written again)
      const sent = await Promise.allSettled([
        ...got.flatMap((p) => (p.bot ? [bots.send(p.bot.id, text.trim(), paths, room?.id, all)] : [])),
        ...(far.length ? [bots.pass(far.map((p) => p.name), text.trim(), room!.id, all)] : []),
      ]);
      const no = sent.find((r) => r.status === "rejected");
      if (no && sent.some((r) => r.status === "fulfilled")) toastErr(no.reason);
      else if (no) throw no.reason;
    });
    setBusy(false);
    if (ok) { setText(""); setImages(NONE); await look(); onSent(); }
  };
  const chips = [...people.map((p) => ({ key: p.key, name: p.name, on: named ? got.includes(p) : !everyone && p === picked[0] })), ...(crew.length > 1 ? [{ key: ALL, name: "All bots", on: named ? crew.every((p) => got.includes(p)) : everyone }] : [])];
  return (
    <div className="shrink-0 border-t border-line bg-panel p-2">
      {own.admin && first && !text && <div className="flex gap-1.5 overflow-x-auto pb-2">{STARTERS.map((s) => <button key={s} className="shrink-0 rounded-full border border-line px-3 py-1.5 text-[12.5px] text-muted active:bg-hover" onClick={() => { setText(s.replace("…", " ")); box.current?.focus(); }}>{s}</button>)}</div>}
      {at.names.length > 0 ? (
        <div role="listbox" aria-label="Bots" className="mb-2 max-h-[34vh] overflow-y-auto rounded-xl border border-line bg-raised py-1">
          {at.names.map((n) => { const p = people.find((x) => x.name === n); return (
            // (the keyboard stays open: the box keeps the focus)
            <button key={n} role="option" aria-selected={false} onPointerDown={(e) => e.preventDefault()} onMouseDown={(e) => e.preventDefault()} onClick={() => at.choose(n)} className="flex w-full items-center gap-2.5 px-3 py-2 text-left active:bg-hover">
              {p ? <BotIcon className="size-4 shrink-0 text-accent" /> : <Users className="size-4 shrink-0 text-accent" />}
              <span className="shrink-0 text-[14px]">{n}</span><span className="min-w-0 truncate text-[12px] text-faint">{p ? [p.admin ? "Gives it to the right bot" : p.bot?.role, p.where && `on ${p.where}`].filter(Boolean).join(" · ") : "Every bot of this topic"}</span>
            </button>
          ); })}
        </div>
      ) : people.length > 1 && (
        <div className="flex max-h-[6.5rem] flex-wrap gap-1.5 overflow-y-auto pb-2" role="group" aria-label="Who gets the message">
          {chips.map((c) => <button key={c.key} aria-pressed={c.on} onClick={() => { if (!named) setTo(c.key); else if (!c.on) at.add(c.key === ALL ? EVERYONE : c.name); }} className={clsx("max-w-full truncate rounded-full border px-3 py-1 text-[12.5px]", c.on ? "border-accent bg-accent/10 font-semibold text-accent" : "border-line text-muted active:bg-hover")}>{c.name}</button>)}
        </div>
      )}
      {far.length > 0 && <div className="flex items-start gap-1.5 px-1 pb-2 text-[11.5px] text-faint"><Monitor className="mt-0.5 size-3.5 shrink-0" /><span className="min-w-0">{far.map((p) => `${p.name} runs on ${p.where}`).join(", ")}. It's sent when that computer is connected, and the answer comes here.</span></div>}
      {images.length > 0 && <div className="flex flex-wrap gap-1.5 pb-2">{images.map((f, n) => <span key={n} className="flex items-center gap-1.5 rounded-full bg-hover px-2.5 py-1 text-[12px]"><Paperclip className="size-3" /><span className="max-w-32 truncate">{f.name || "Picture"}</span><button aria-label="Remove" onClick={() => setImages((x) => x.filter((y) => y !== f))}><X className="size-3.5" /></button></span>)}</div>}
      <div className="flex items-end gap-1.5">
        <input ref={picker} type="file" accept="image/*" multiple hidden onChange={(e) => { const fs = Array.from(e.target.files ?? []); e.target.value = ""; setImages((x) => [...x, ...fs]); }} />
        <button aria-label="Add image" disabled={busy || !online} onClick={() => picker.current?.click()} className="flex size-10 shrink-0 items-center justify-center rounded-full text-muted active:bg-hover disabled:opacity-40"><ImagePlus className="size-5" /></button>
        <TextArea ref={box} rows={1} value={text} placeholder={room ? `To ${everyone ? "all bots" : picked[0].name}. @ names one or more` : own.admin ? "Ask or instruct the team" : `Tell ${own.name} what to do`} onChange={(e) => { setText(e.target.value); at.onSelect(e); }} onSelect={at.onSelect} className="max-h-40 min-h-10 flex-1 resize-none !py-2"
          onKeyDown={(e) => { if (!at.onKey(e) && e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); void send(); } }} />
        <button aria-label="Send" disabled={busy || !online || (!text.trim() && !images.length)} onClick={() => void send()} className="flex size-10 shrink-0 items-center justify-center rounded-full bg-accent text-accent-fg active:brightness-90 disabled:opacity-40">{busy ? <Spinner className="text-accent-fg" /> : <ArrowUp className="size-5" />}</button>
      </div>
    </div>
  );
}

// ------------------------------------------------------------------ the steps of a task

export function BotJob({ botId, job }: { botId: string; job: string }) {
  const bot = useBot(botId);
  const working = bot?.job === job;
  const log = useLoad(() => bots.log(job), [job, working], working ? 3000 : undefined);
  const el = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const n = log.data?.steps.length ?? 0;
  useLayoutEffect(() => { if (stick.current && el.current) el.current.scrollTop = el.current.scrollHeight; }, [n]);
  const j = log.data?.job;
  const shown = useMemo(() => helpers(log.data?.steps ?? [], working), [log.data, working]);
  const started = shown.filter((s) => s.kind === "helper").length;
  return (
    <Screen title={j?.title ?? "Details"} sub={j ? `${bot?.name ?? ""} · ${hm(j.startedAt ?? j.createdAt)}${j.finishedAt ? `, took ${duration(j.finishedAt - (j.startedAt ?? j.createdAt))}` : working ? " · working" : ""}${started ? ` · ${started} agent${started === 1 ? "" : "s"}` : ""}` : undefined} scroll={false} className="">
      <div ref={el} className="selectable min-h-0 flex-1 overflow-y-auto bg-app px-3 py-2 font-mono text-[12px] leading-[1.55]" onScroll={(e) => { const x = e.currentTarget; stick.current = x.scrollHeight - x.scrollTop - x.clientHeight < 60; }}>
        {log.data ? n === 0 ? <Empty title={j?.state === "queued" ? "It hasn't started yet" : "The steps of this task aren't kept any more"} /> : shown.map((s, k) => (s.kind === "helper" ? <HelperBlock key={s.id} h={s} /> : <Line key={k} s={s} />)) : log.error ? <ErrorBox error={log.error} onRetry={log.reload} /> : <Loading />}
      </div>
    </Screen>
  );
}

/** An agent the bot started: one line, with what it does now while it works; a tap shows its steps. */
function HelperBlock({ h }: { h: Helper }) {
  const [open, setOpen] = useState(false);
  const now = h.state === "working" ? h.steps.filter((s) => s.kind !== "output").pop() : undefined;
  return (
    <div className="my-2 rounded-xl border border-line bg-raised font-sans">
      <button className="flex w-full items-center gap-2.5 px-3 py-2 text-left" aria-expanded={open} onClick={() => setOpen(!open)}>
        {h.state === "working" ? <Spinner className="size-4 shrink-0 text-accent" /> : h.state === "done" ? <Check className="size-4 shrink-0 text-ok" /> : <X className={clsx("size-4 shrink-0", h.state === "failed" ? "text-danger" : "text-faint")} />}
        <span className="min-w-0 flex-1"><span className="block truncate text-[13px]"><span className="text-muted">Agent </span>{h.name}</span><span className="block truncate text-[11.5px] text-faint">{now ? (now.kind === "tool" ? plainTool(now.text) : now.text) : `${HELPER[h.state]}${h.end ? ` · ${duration(h.end - h.at)}` : ""}`}</span></span>
        <ChevronRight className={clsx("size-4 shrink-0 text-faint", open && "rotate-90")} />
      </button>
      {open && <div className="border-t border-line px-3 py-2 font-mono">{h.steps.length ? h.steps.map((s, k) => <Line key={k} s={s} />) : <span className="text-faint">{h.state === "working" ? "Nothing yet." : "It says nothing about its steps."}</span>}</div>}
    </div>
  );
}

function Line({ s }: { s: Step }) {
  const [all, setAll] = useState(false);
  if (s.kind === "output") {
    const lines = s.text.split("\n");
    const long = lines.length > 6;
    return (
      <div className="mb-1 border-l-2 border-line pl-2 break-words whitespace-pre-wrap text-faint">
        {all || !long ? s.text : lines.slice(0, 6).join("\n")}
        {long && <button className="block py-0.5 text-muted" onClick={() => setAll(!all)}>{all ? "Less" : `… ${lines.length - 6} more lines`}</button>}
      </div>
    );
  }
  return <div className={clsx("mt-1 break-words whitespace-pre-wrap", s.kind === "tool" ? "text-info" : s.kind === "problem" ? "text-danger" : s.kind === "start" ? "mt-3 text-faint first:mt-0" : "text-fg")}>{s.kind === "tool" ? `› ${plainTool(s.text)}` : s.kind === "start" ? `${hm(s.at)} · ${s.text}` : s.text}</div>;
}

// ------------------------------------------------------------------ about a bot

export function BotAbout({ botId }: { botId: string }) {
  const bot = useBot(botId);
  const settings = useBots((s) => s.state?.settings);
  const readonly = useReadonly();
  const [off, setOff] = useState(false);
  const [deleting, setDeleting] = useState(false);
  if (!bot) return <Screen title="Bot"><Loading /></Screen>;
  const set = (t: Tell | null) => {
    const notifyBots = { ...settings?.notifyBots };
    if (t) notifyBots[botId] = t; else delete notifyBots[botId];
    void tried(() => bots.notify({ notifyBots })).then(() => loadBots());
  };
  const pause = (paused: boolean) => void tried(() => bots.pause(botId, paused)).then(() => loadBots());
  return (
    <Screen title={bot.name} sub={`${bot.project} · ${statusText(bot)}`}>
      {bot.role && <Card><div className="text-[11.5px] text-muted">What it's responsible for</div><div className="selectable text-[14px]">{bot.role}</div></Card>}
      {bot.rules.length > 0 && <Card><RuleList rules={bot.rules} /></Card>}
      {bot.instructions && <Card><div className="text-[11.5px] text-muted">Special instructions</div><div className="selectable text-[13.5px] whitespace-pre-wrap">{bot.instructions}</div></Card>}
      {!bot.admin && <Note>To change a rule, tell the Admin in a sentence. It shows you the change, and it counts after your yes.</Note>}
      <Section>Notifications on your phone</Section>
      <Choices value={settings?.notifyBots[botId]} none={TELL.find(([v]) => v === settings?.notify)?.[1] ?? ""} onPick={set} />
      <Reminders bot={bot} />
      <Section>How it runs</Section>
      <Item icon={<Clock className="size-4" />} title={bot.hours.from ? `${bot.hours.from} to ${bot.hours.to}` : "Day and night"} meta={bot.plans.filter((p) => p.enabled).map((p) => p.text).join("; ") || "No plans by the clock"} />
      <Item icon={<Send className="size-4" />} title={`Telegram ${bot.telegram.enabled ? "on" : "off"}`} meta={bot.telegram.enabled ? bot.telegram.username || "Connected" : "Set it up on the computer"} />
      {!readonly && bot.status !== "elsewhere" && <Item icon={<Power className="size-4" />} title={bot.paused ? "It's switched off" : "Switched on"} meta={bot.paused ? "It does nothing until you switch it on" : "It takes messages, tasks and plans"} right={<Btn size="sm" onClick={() => (bot.paused ? pause(false) : setOff(true))}>{bot.paused ? "Switch on" : "Switch off"}</Btn>} />}
      <Confirm open={off} title={`Switch ${bot.name} off?`} confirm="Switch off" onCancel={() => setOff(false)} onConfirm={() => { setOff(false); pause(true); }}>It stops what it does now, and does nothing until you switch it on again.</Confirm>
      {!readonly && !bot.admin && <Btn variant="ghost" block className="text-danger" onClick={() => setDeleting(true)}><Trash2 className="size-4" />Delete {bot.name}</Btn>}
      <Confirm open={deleting} danger title={`Delete ${bot.name}?`} confirm="Delete" onCancel={() => setDeleting(false)}
        onConfirm={() => { setDeleting(false); void tried(() => bots.remove(botId), `${bot.name} is deleted`).then((ok) => { void loadBots(); if (ok) nav.reset([{ s: "computers" }, { s: "bots" }]); }); }}>Its chat, rules and plans are deleted on the computer, and it leaves its topics. This can't be undone.</Confirm>
    </Screen>
  );
}
