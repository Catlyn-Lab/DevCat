// A bot's chat: what it did, what it needs, in a few words. Every step behind it is one click away
// (Details.tsx), like the agent's own terminal.
import { open as pickFiles } from "@tauri-apps/plugin-dialog";
import clsx from "clsx";
import { ArrowDown, ArrowUp, ArrowUpRight, Ban, Bot as BotIcon, Check, ChevronRight, CircleHelp, Clock, ListTree, MessageSquareShare, Paperclip, PencilLine, Play, ShieldQuestion, Square, TriangleAlert, Users, X } from "lucide-react";
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Button, Spinner } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { toast } from "sonner";
import { Markdown } from "../claude/Markdown";
import { basename } from "../files/format";
import type { Placed } from "./MapView";
import { botsApi, type Answer, type Bot, type Item, type Told, type Where } from "./api";
import { actOn, chatKey, loadChat, look, sendTo, showChat, useBots, useUnreachable } from "./store";
import { OUTCOME, agentName, agentsText, changes, hm, onTheWay, plainTool, request, toNames, waitsAt, waitsText, withoutQuiet, EVERYONE, byUser, cantPass, mentioned, toWhom, type Room, type Sending } from "./logic";
import { useMentions } from "./useMentions";
import { useFollow } from "./follow";
import { FileCard } from "./parts";
import { RuleLists } from "./Rules";

export const day = (ms: number) => new Date(ms).toDateString();
export const dayLabel = (ms: number) => (day(ms) === day(Date.now()) ? "Today" : day(ms) === day(Date.now() - 86_400_000) ? "Yesterday" : new Date(ms).toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" }));

export function Chat({ bot, computer, team, onDetails, starters }: { bot: Bot; computer: Where; team: Placed[]; onDetails: (job: string) => void; starters: string[] }) {
  const key = chatKey(computer, bot.id);
  const chat = useBots((s) => s.chats[key]);
  const live = useBots((s) => s.live[key]);
  useEffect(() => showChat(computer, bot.id), [computer, bot.id]);
  const all = chat?.items;
  const items = useMemo(() => withoutQuiet(all ?? [], bot.job), [all, bot.job]);
  const sending = onTheWay(items, useBots((s) => s.sending[key]) ?? NONE);
  const { scroller, inner, up, toEnd, hold, onScroll } = useFollow([items.length, items[items.length - 1]?.state, live, bot.status, sending.length]);
  const card = waitsAt(bot, items);
  const away = useUnreachable(computer);

  const working = bot.job && (bot.status === "working" || bot.status === "asks");
  return (
    <div className="relative flex h-full min-h-0 flex-col">
      <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto px-4" onScroll={onScroll}>
        <div ref={inner} className="mx-auto flex max-w-[740px] flex-col gap-3 py-5">
          {chat?.more && <Button size="sm" variant="ghost" className="self-center" onClick={() => void loadChat(computer, bot.id, true)}>Earlier messages</Button>}
          {!chat?.loaded ? !away && <Spinner className="self-center" /> : items.length === 0 ? <Welcome bot={bot} /> : items.map((i, n) => (
            <div key={i.id} data-entry={i.id} className="flex flex-col gap-3">
              {(n === 0 || day(items[n - 1].at) !== day(i.at)) && <div className="self-center text-[11px] text-faint">{dayLabel(i.at)}</div>}
              <Entry item={i} bot={bot} computer={computer} onDetails={onDetails} last={items[n + 1]?.job !== i.job && i.job !== bot.job} first={n === 0 || items[n - 1].from.id !== i.from.id || items[n - 1].from.kind !== i.from.kind} />
            </div>
          ))}
          {working && <Live bot={bot} computer={computer} onDetails={onDetails} />}
          <OnTheWay list={sending} />
        </div>
      </div>
      {up && <button title="To the newest message" className="absolute bottom-36 left-1/2 flex size-7 -translate-x-1/2 items-center justify-center rounded-full border border-line bg-raised text-muted shadow-lg hover:text-fg" onClick={toEnd}><ArrowDown className="size-4" /></button>}
      {away && computer && <Away text={away} onRetry={() => look(computer)} />}
      {card && (bot.queued > 0 || up) && <Waits text={waitsText(bot)} onShow={() => { hold(); inner.current?.querySelector(`[data-entry="${card.id}"]`)?.scrollIntoView({ block: "center" }); }} />}
      <Composer bot={bot} computer={computer} team={team} starters={items.length < 3 ? starters : []} last={all?.[all.length - 1]?.id ?? null} />
    </div>
  );
}

const NONE: Sending[] = [];
/** What the user sent and the bot doesn't have yet. */
export const OnTheWay = ({ list }: { list: Sending[] }) => <>{list.map((s) => (
  <div key={s.id} className="flex max-w-[80%] flex-col items-end gap-1 self-end opacity-70">
    <div className="selectable rounded-2xl rounded-br-sm bg-raised px-3.5 py-2 whitespace-pre-wrap">{s.text || "Files"}</div>
    <span className="text-[11px] text-faint">Sending…</span>
  </div>
))}</>;

/** The bot's computer can't be reached: said where they write, with what to do. */
function Away({ text, onRetry }: { text: string; onRetry: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  return (
    <div className="shrink-0 px-4 pb-2">
      <div className="mx-auto flex max-w-[740px] items-center gap-2 rounded-lg border border-warn/50 bg-warn/5 px-3 py-1.5 text-xs">
        <TriangleAlert className="size-4 shrink-0 text-warn" /><span className="selectable min-w-0 flex-1">{text}</span><Button size="sm" loading={busy} onClick={() => { setBusy(true); void onRetry().finally(() => setBusy(false)); }}>Try again</Button>
      </div>
    </div>
  );
}

/** The bot stands still until the user answers: said where they write, since the card may be far up. */
export const Waits = ({ text, onShow }: { text: string; onShow: () => void }) => (
  <div className="shrink-0 px-4 pb-2">
    <div className="mx-auto flex max-w-[740px] items-center gap-2 rounded-lg border border-warn/50 bg-warn/5 px-3 py-1.5 text-xs">
      <ShieldQuestion className="size-4 shrink-0 text-warn" /><span className="min-w-0 flex-1">{text}</span><Button size="sm" onClick={onShow}>Show the question</Button>
    </div>
  </div>
);

/** What the bot does now. `named`: among others, with its name. */
export function Live({ bot, computer, onDetails, named }: { bot: Bot; computer: Where; onDetails: (job: string) => void; named?: boolean }) {
  const live = useBots((s) => s.live[chatKey(computer, bot.id)]);
  const writing = live?.writing ?? bot.writing;
  const agents = live?.agents ?? bot.agents ?? [];
  return (
    <div className="flex items-start gap-2 text-muted">
      <Spinner className="mt-0.5 size-3.5 text-accent" />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="truncate">{named && <b className="font-medium text-fg">{bot.name} </b>}{bot.status === "asks" ? "Waiting for your answer" : plainTool(live?.doing || bot.doing || "") || "Working"}</span>
        {agents.length > 0 && <button className="flex items-center gap-1 self-start text-left text-xs text-info hover:underline" title="Agents it started for parts of this task. Details shows what each does." onClick={() => onDetails(bot.job!)}><BotIcon className="size-3 shrink-0" /><span className="line-clamp-2">{agentsText(agents)}</span></button>}
        {writing && <span className="line-clamp-2 text-xs text-faint">{writing.slice(-220)}</span>}
      </div>
      <button className="flex items-center gap-1 text-xs hover:text-fg" onClick={() => onDetails(bot.job!)}><ListTree className="size-3.5" />Details</button>
      <button title="Ends what it does, and drops what waits for it" className="flex items-center gap-1 text-xs hover:text-danger" onClick={() => void actOn(computer, () => botsApi.stop(computer, bot.id))}><Square className="size-3" />Stop</button>
    </div>
  );
}

function Welcome({ bot }: { bot: Bot }) {
  if (!bot.admin) return (
    <div className="flex flex-col items-center gap-1.5 py-10 text-center text-muted">
      <BotIcon className="size-7 text-accent" />
      <span className="font-medium text-fg">{bot.name}</span>
      <span className="max-w-md text-xs">{bot.role || "Tell it what to do."}</span>
    </div>
  );
  return (
    <div className="flex flex-col gap-3 py-6">
      <div className="flex items-center gap-2 text-[15px] font-semibold"><BotIcon className="size-5 text-accent" />Hi, I'm the Admin of {bot.project}</div>
      <p className="text-muted">Tell me in your own words what you need. I make the bots, give each task to the right one, and tell you how it goes. There's no form to fill in.</p>
      <div className="flex flex-col gap-2 rounded-lg border border-line bg-panel p-3 text-xs text-muted">
        <span className="font-medium text-fg">A good bot has</span>
        <span><b className="text-fg">One job.</b> "Reviews our pull requests", not "helps with everything".</span>
        <span><b className="text-fg">A way to tell it's done.</b> Tests pass, a page looks right, a report every Monday.</span>
        <span><b className="text-fg">Clear limits.</b> What it does by itself, what it asks you first, what it never does. New bots ask before anything leaves this computer.</span>
        <span><b className="text-fg">Hours, if you like.</b> It can work day and night, or check something every morning at 9.</span>
      </div>
    </div>
  );
}

const Who = ({ children }: { children: ReactNode }) => <div className="flex items-center gap-1.5 text-xs text-muted"><BotIcon className="size-3.5 text-accent" />{children}</div>;

export const Entry = memo(function Entry({ item: i, bot, computer, onDetails, first, last, group, to }: { item: Item; bot: Bot; computer: Where; onDetails: (job: string) => void; first: boolean; /** The last entry of its task. */ last: boolean; /** In a group chat: who a message is for. */ group?: boolean; /** In a group chat: the names of all who got it. */ to?: string }) {
  const mine = byUser(i);
  const details = last && i.job && !mine && i.kind !== "notice" && (
    <button title="Every step of this task" className="flex items-center gap-1 self-start text-[11px] text-faint hover:text-fg" onClick={() => onDetails(i.job)}><ListTree className="size-3" />Details · {hm(i.at)}</button>
  );
  if (i.kind === "notice") return <div className="selectable self-center text-center text-xs text-faint">{group && `${bot.name}: `}{i.text}</div>;
  if (mine) return (
    <div className="flex max-w-[80%] flex-col items-end gap-1 self-end">
      <div className="selectable rounded-2xl rounded-br-sm bg-raised px-3.5 py-2 whitespace-pre-wrap">{i.text}
        {i.data?.handed && <span className="mt-1 flex items-center gap-1 text-xs text-muted" title="The bot has the whole chat"><MessageSquareShare className="size-3 shrink-0" />{i.data.handed.agent}{i.data.handed.title && `: ${i.data.handed.title}`}</span>}
        {i.data?.attached?.map((f: string) => <span key={f} className="mt-1 flex items-center gap-1 text-xs text-muted"><Paperclip className="size-3" />{basename(f)}</span>)}
      </div>
      {group && <span className="text-[11px] text-faint">to {to || bot.name}</span>}
      {i.from.via !== "app" && <span className="text-[11px] text-faint">from {i.from.via === "phone" ? "the phone" : i.from.via === "telegram" ? "Telegram" : "another computer"} · {hm(i.at)}</span>}
    </div>
  );
  const wrote = toNames(i);
  const name = i.from.name || (i.from.kind === "schedule" ? "Its plan" : bot.name);
  return (
    <div className="flex flex-col gap-1.5">
      {(first || wrote || i.from.id !== bot.id) && i.kind !== "task" && <Who>{name}{wrote && <span className="truncate text-faint">to {wrote}</span>}{i.data?.about && <span className="truncate text-faint">answered on “{i.data.about}”</span>}</Who>}
      {i.kind === "text" ? <div className="selectable"><Markdown text={i.text} cwd={computer ? null : bot.folder} /></div>
        : i.kind === "say" ? <div className="selectable whitespace-pre-wrap text-muted">{i.text}</div>
        : i.kind === "file" ? <FileCard computer={computer} bot={bot.id} data={i.data} text={i.text} />
        : i.kind === "task" ? <Task item={i} bot={bot} />
        : i.kind === "problem" ? <div className="selectable flex items-start gap-2 rounded-lg border border-danger/30 bg-danger/10 px-3 py-2"><TriangleAlert className="mt-0.5 size-4 shrink-0 text-danger" /><span className="whitespace-pre-wrap">{i.text}</span></div>
        : i.kind === "approval" ? <Approval item={i} bot={bot} computer={computer} />
        : i.kind === "question" ? <Question item={i} bot={bot} computer={computer} />
        : i.kind === "draft" ? <Draft item={i} bot={bot} computer={computer} />
        : i.kind === "change" ? <ChangeCard item={i} bot={bot} computer={computer} /> : null}
      {details}
    </div>
  );
});

function Task({ item: i, bot }: { item: Item; bot: Bot }) {
  const [open, setOpen] = useState(false);
  const h = i.data?.handover;
  const gave = i.data?.to;
  const head = gave ? `Asked ${gave}${i.data.computer ? ` (on ${i.data.computer})` : ""}` : i.from.kind === "schedule" ? "It's time for" : `${agentName(i.from.name) || "Someone"} gave ${bot.name} a task`;
  return (
    <div className="rounded-lg border border-line bg-panel">
      <button className="flex w-full items-center gap-2 px-3 py-2 text-left" onClick={() => setOpen(!open)} disabled={!h}>
        {gave ? <ArrowUpRight className="size-4 shrink-0 text-info" /> : i.from.kind === "schedule" ? <Clock className="size-4 shrink-0 text-muted" /> : <Play className="size-4 shrink-0 text-accent" />}
        <span className="flex min-w-0 flex-1 flex-col"><span className="text-xs text-muted">{head}</span><span className={clsx("selectable", !open && "line-clamp-2")}>{i.text}</span></span>
        {h && <ChevronRight className={clsx("size-4 shrink-0 text-faint", open && "rotate-90")} />}
      </button>
      {open && h && (
        <dl className="selectable grid grid-cols-[110px_1fr] gap-x-3 gap-y-1.5 border-t border-line px-3 py-2.5 text-xs">
          {([["Done already", h.done], ["Left to do", h.left], ["Finished when", h.finishedWhen], ["Branch", h.branch]] as const).map(([k, v]) => [<dt key={k} className="text-muted">{k}</dt>, <dd key={`${k}v`} className="whitespace-pre-wrap">{v}</dd>])}
        </dl>
      )}
    </div>
  );
}

function Outcome({ item }: { item: Item }) {
  const by = item.data?.answeredBy;
  return <span className={clsx("flex items-center gap-1 text-xs", item.state === "allowed" || item.state === "answered" ? "text-ok" : "text-faint")}>{item.state === "allowed" || item.state === "answered" ? <Check className="size-3.5" /> : <X className="size-3.5" />}{OUTCOME[item.state]}{by && by !== "app" ? ` (${by === "phone" ? "on the phone" : by === "telegram" ? "on Telegram" : "elsewhere"})` : ""}</span>;
}

function useAnswer(item: Item, bot: Bot, computer: Where) {
  const [busy, setBusy] = useState(false);
  return { busy, answer: async (a: Answer) => { setBusy(true); await actOn(computer, () => botsApi.answer(computer, bot.id, item.id, a)); setBusy(false); } };
}

/** Sets the card aside: nothing runs, and the bot isn't woken for it. Not for a computer with DevCat 0.47 or older. */
function CancelBtn({ computer, busy, answer }: { computer: Where; busy: boolean; answer: (a: Answer) => Promise<void> }) {
  const can = useBots((s) => !!s.states[computer ?? ""]?.waiting);
  return can ? <Button variant="ghost" disabled={busy} title="Not needed any more: nothing is done, and the bot doesn't start work because of it" onClick={() => void answer({ decision: "cancel" })}><Ban className="size-3.5" />Cancel</Button> : null;
}

const Card = ({ icon, title, children, open }: { icon: ReactNode; title: ReactNode; children: ReactNode; open: boolean }) => (
  <div className={clsx("flex flex-col gap-2.5 rounded-lg border p-3", open ? "border-warn/50 bg-warn/5" : "border-line bg-panel")}>
    <div className="flex items-start gap-2 font-medium"><span className="mt-0.5 shrink-0">{icon}</span><span className="selectable min-w-0">{title}</span></div>
    {children}
  </div>
);

/** Says no with a reason, or asks for something else. */
function Note({ label, send, onCancel }: { label: string; send: (t: string) => void; onCancel: () => void }) {
  const [text, setText] = useState("");
  return (
    <div className="flex gap-2">
      <input autoFocus value={text} onChange={(e) => setText(e.target.value)} placeholder={label} className="h-7 flex-1 rounded-md border border-line bg-app px-2 focus:border-accent focus:outline-none"
        onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) send(text.trim()); if (e.key === "Escape") onCancel(); }} />
      <Button onClick={() => send(text.trim())}>Send</Button>
    </div>
  );
}

function Approval({ item: i, bot, computer }: { item: Item; bot: Bot; computer: Where }) {
  const { busy, answer } = useAnswer(i, bot, computer);
  const [no, setNo] = useState(false);
  const open = i.state === "open";
  const { title, code, plain } = request(i);
  return (
    <Card open={open} icon={<ShieldQuestion className="size-4 text-warn" />} title={plain ? <><span className="block text-xs font-normal text-muted">{open ? "May I do this?" : "It asked"}</span>{title}</> : title}>
      {code && (
        <details open={!plain} className="text-xs text-muted">
          <summary className="cursor-pointer hover:text-fg">{i.data.run || i.data.tool === "Bash" || i.data.tool === "shell" ? "The exact command" : "Exactly what it does"}</summary>
          <pre className="selectable mt-1.5 max-h-48 overflow-auto rounded-md border border-line bg-app px-2.5 py-1.5 font-mono text-xs whitespace-pre-wrap text-fg">{code}</pre>
        </details>
      )}
      {i.data.why && <span className="text-xs text-muted">It asks because {i.data.why}</span>}
      {!open ? <Outcome item={i} /> : no ? <Note label="What should it do instead? (you can leave this empty)" send={(note) => void answer({ decision: "deny", note })} onCancel={() => setNo(false)} /> : (
        <div className="flex flex-wrap gap-2">
          <Button variant="primary" loading={busy} onClick={() => void answer({ decision: "allow" })}>Yes</Button>
          {i.data.always && <Button disabled={busy} onClick={() => void answer({ decision: "always" })} title="Not asked again for this until the task is done">Yes, for this whole task</Button>}
          <Button disabled={busy} onClick={() => setNo(true)}>No</Button>
          <CancelBtn computer={computer} busy={busy} answer={answer} />
        </div>
      )}
    </Card>
  );
}

type Q = { question: string; header?: string; multiSelect?: boolean; options?: { label: string; description?: string }[] };
function Question({ item: i, bot, computer }: { item: Item; bot: Bot; computer: Where }) {
  const { busy, answer } = useAnswer(i, bot, computer);
  const qs: Q[] = i.data.questions ?? [];
  const [picked, setPicked] = useState<Record<string, string>>({});
  const open = i.state === "open";
  const one = qs.length === 1 && !qs[0].multiSelect;
  const said: Record<string, string> = i.data.answer?.answers ?? {};
  const ready = qs.every((q) => picked[q.question]?.trim());
  return (
    <Card open={open} icon={<CircleHelp className="size-4 text-info" />} title={qs.length === 1 ? qs[0].question : "A few questions"}>
      {qs.map((q) => (
        <div key={q.question} className="flex flex-col gap-1.5">
          {qs.length > 1 && <span className="selectable text-xs">{q.question}</span>}
          {!open ? <span className="selectable text-xs text-muted">{said[q.question] ?? ""}</span> : (
            <>
              <div className="flex flex-wrap gap-1.5">
                {q.options?.map((o) => {
                  const now = (picked[q.question] ?? "").split(", ").filter(Boolean);
                  const on = q.multiSelect ? now.includes(o.label) : picked[q.question] === o.label;
                  return <Button key={o.label} disabled={busy} title={o.description} className={clsx(on && "!border-accent text-accent")} onClick={() => {
                    if (one) return void answer({ answers: { [q.question]: o.label } });
                    setPicked({ ...picked, [q.question]: q.multiSelect ? (on ? now.filter((x) => x !== o.label) : [...now, o.label]).join(", ") : o.label });
                  }}>{o.label}</Button>;
                })}
              </div>
              <input value={picked[q.question] ?? ""} onChange={(e) => setPicked({ ...picked, [q.question]: e.target.value })} placeholder={q.options?.length ? "Or type an answer" : "Type your answer"}
                className="h-7 rounded-md border border-line bg-app px-2 focus:border-accent focus:outline-none"
                onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing && ready) void answer({ answers: picked }); }} />
            </>
          )}
        </div>
      ))}
      {!open ? <Outcome item={i} /> : <div className="flex gap-2"><Button variant="primary" disabled={!ready} loading={busy} onClick={() => void answer({ answers: picked })}>Answer</Button><CancelBtn computer={computer} busy={busy} answer={answer} /></div>}
    </Card>
  );
}

function Draft({ item: i, bot, computer }: { item: Item; bot: Bot; computer: Where }) {
  const { busy, answer } = useAnswer(i, bot, computer);
  const [other, setOther] = useState(false);
  const b = i.data.bot as Bot;
  const open = i.state === "open";
  return (
    <Card open={open} icon={<BotIcon className="size-4 text-accent" />} title={<>New bot: {b.name}</>}>
      <span className="selectable">{b.role}</span>
      <RuleLists rules={b.rules} />
      {b.plans?.length > 0 && <span className="text-xs text-muted">By the clock: {b.plans.map((p) => p.text).join("; ")}</span>}
      {b.instructions && <details className="text-xs text-muted"><summary className="cursor-pointer hover:text-fg">How it works</summary><div className="selectable mt-1 whitespace-pre-wrap">{b.instructions}</div></details>}
      {!open ? <Outcome item={i} /> : other ? <Note label="What should be different?" send={(note) => void answer({ decision: "deny", note })} onCancel={() => setOther(false)} /> : (
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="primary" loading={busy} onClick={() => void answer({ decision: "allow" })}>Create {b.name}</Button>
          <Button disabled={busy} onClick={() => setOther(true)}>Change something</Button>
          <CancelBtn computer={computer} busy={busy} answer={answer} />
          <span className="text-xs text-faint">You can change all of it later.</span>
        </div>
      )}
    </Card>
  );
}

function ChangeCard({ item: i, bot, computer }: { item: Item; bot: Bot; computer: Where }) {
  const { busy, answer } = useAnswer(i, bot, computer);
  const [no, setNo] = useState(false);
  const { before, after } = i.data as { before: Told; after: Told };
  const open = i.state === "open";
  const row = (sign: "-" | "+", label: string, text: string, key: string) => (
    <div key={key} className={clsx("selectable flex gap-2 rounded px-2 py-1 text-xs whitespace-pre-wrap", sign === "-" ? "bg-danger/10" : "bg-ok/10")}><span className={sign === "-" ? "text-danger" : "text-ok"}>{sign}</span><span className="shrink-0 text-muted">{label}</span><span className="min-w-0">{text}</span></div>
  );
  return (
    <Card open={open} icon={<PencilLine className="size-4 text-accent" />} title={<>{i.data.bot}: {i.data.what}</>}>
      <div className="flex max-h-72 flex-col gap-1 overflow-auto">
        {changes(before, after).map((c, n) => row(c.sign, c.label, c.text, String(n)))}
      </div>
      {!open ? <Outcome item={i} /> : no ? <Note label="What should be different?" send={(note) => void answer({ decision: "deny", note })} onCancel={() => setNo(false)} /> : (
        <div className="flex gap-2">
          <Button variant="primary" loading={busy} onClick={() => void answer({ decision: "allow" })}>Yes, change it</Button>
          <Button disabled={busy} onClick={() => setNo(true)}>No</Button>
          <CancelBtn computer={computer} busy={busy} answer={answer} />
        </div>
      )}
    </Card>
  );
}

const ALL = "*";
const drafts = new Map<string, string>();
/** Who can be written to. No `bot`: one on a computer that only `computer` reaches, which passes the message on. */
interface Person { key: string; name: string; admin: boolean; bot?: Bot; computer: Where; where: string }
/** `team`: the others that can be written to from here. `room`: the topic whose group chat this is. */
export function Composer({ bot, computer, team, starters, room, last }: { bot: Bot; computer: Where; team: Placed[]; starters: string[]; room?: Room; /** The chat's last entry. */ last: string | null }) {
  const key = room?.key ?? chatKey(computer, bot.id);
  const [text, setText] = useState(drafts.get(key) ?? "");
  const [files, setFiles] = useState<string[]>([]);
  // (the team chat can write to one bot directly)
  const [to, setTo] = useState("");
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => { drafts.set(key, text); }, [key, text]);
  useLayoutEffect(() => { const el = box.current; if (el) { el.style.height = "auto"; el.style.height = `${Math.min(el.scrollHeight, 220)}px`; } }, [text]);
  const people = useMemo((): Person[] => [
    ...[{ bot, computer, where: "" }, ...team].map((p) => ({ key: chatKey(p.computer, p.bot.id), name: p.bot.name, admin: p.bot.admin, ...p })),
    ...(room?.members ?? []).filter((m) => !m.id && m.where).map((m) => ({ key: `${m.where}:${m.name}`, name: m.name, admin: false, computer: m.computer || null, where: m.where })),
  ], [bot, computer, team, room]);
  const crew = people.filter((p) => !p.admin);
  // (in a topic: all its bots at once. The Admin answers for all when it's asked itself)
  const picked = room && to === ALL ? crew : [people.find((p) => p.key === to) ?? people[0]];
  // in a topic an @ says who it's for, one or several
  const named = !!room && mentioned(text, [...people.map((p) => p.name), EVERYONE]).length > 0;
  const got = room ? toWhom(text, people, picked) : picked;
  const at = useMentions(text, setText, box, room ? people : null);
  const gone = got.find((p) => p.bot?.status === "elsewhere");
  const away = !room && !!gone;
  const remote = got.some((p) => p.computer || !p.bot);
  const far = got.filter((p) => !p.bot);
  const names = !named && to === ALL && room ? "all bots" : got.map((p) => p.name).join(", ");
  const states = useBots((s) => s.states);

  const send = async () => {
    if ((!text.trim() && !files.length) || (remote && files.length)) return;
    if (gone) return void toast.error(`${gone.name} still runs in its old program: move it to DevCat first (its settings → Where it runs)`);
    const old = far.find((p) => !states[p.computer ?? ""]?.passes);
    if (old) return void toast.error(cantPass(old.name, old.where));
    const target = got[0];
    const [t, f] = [text, files];
    setText(""); setFiles([]);
    // (written to another bot, it goes to that one's chat)
    const where = room || target === people[0] ? key : target.key;
    // (those that one computer passes it on to are one message)
    const via = [...new Set(far.map((p) => p.computer))].map((c) => ({ computer: c, names: far.filter((p) => p.computer === c).map((p) => p.name) }));
    const targets = [...got.flatMap((p) => (p.bot ? [{ computer: p.computer, bot: p.bot.id }] : [])), ...via];
    if (!(await sendTo(where, where === key ? last : null, targets, t, f, room, got.length > 1))) { setText((now) => now || t); setFiles((now) => (now.length ? now : f)); return; }
    if (!room && target !== people[0]) toast.success(`${target.name} has it`);
  };
  const add = async (list: File[]) => {
    for (const f of list) {
      try {
        const data = await new Promise<string>((ok, no) => { const r = new FileReader(); r.onload = () => ok(String(r.result).split(",")[1] ?? ""); r.onerror = () => no(r.error); r.readAsDataURL(f); });
        const path = await botsApi.attach(bot.id, f.name || "pasted.png", data);
        setFiles((x) => [...x, path]);
      } catch (e) { toast.error(errMsg(e)); }
    }
  };
  return (
    <div className="shrink-0 px-4 pb-3">
      <div className="mx-auto flex max-w-[740px] flex-col gap-2">
        {starters.length > 0 && !text && <div className="flex flex-wrap gap-1.5">{starters.map((s) => <button key={s} className="rounded-full border border-line px-3 py-1 text-xs text-muted hover:bg-hover hover:text-fg" onClick={() => { setText(s); box.current?.focus(); }}>{s}</button>)}</div>}
        <div className="flex flex-col gap-1.5 rounded-xl border border-line bg-panel p-2.5 focus-within:border-accent/60"
          onDragOver={(e) => { if (!remote) e.preventDefault(); }}
          onDrop={(e) => { if (remote) return; e.preventDefault(); void add([...e.dataTransfer.files]); }}>
          {files.length > 0 && <div className="flex flex-wrap gap-1.5">{files.map((f) => <span key={f} className="flex items-center gap-1 rounded bg-raised px-2 py-0.5 text-xs"><Paperclip className="size-3" />{basename(f)}<button title="Remove" onClick={() => setFiles(files.filter((x) => x !== f))}><X className="size-3" /></button></span>)}</div>}
          {at.names.length > 0 && (
            <div role="listbox" aria-label="Bots" className="flex max-h-[min(40vh,300px)] flex-col gap-0.5 overflow-y-auto border-b border-line pb-1.5">
              {at.names.map((n, k) => { const p = people.find((x) => x.name === n); return (
                <button key={n} ref={(el) => { if (k === at.row) el?.scrollIntoView({ block: "nearest" }); }} role="option" aria-selected={k === at.row} onMouseDown={(e) => { e.preventDefault(); at.choose(n); }}
                  className={clsx("flex min-w-0 shrink-0 items-center gap-2 rounded-md px-2 py-1 text-left text-[12.5px]", k === at.row ? "bg-hover" : "hover:bg-hover/60")}>
                  {p ? <BotIcon className="size-4 shrink-0 text-accent" /> : <Users className="size-4 shrink-0 text-accent" />}
                  <span className="shrink-0 text-fg">{n}</span><span className="min-w-0 truncate text-[11.5px] text-faint">{p ? [p.admin ? "Gives it to the right bot" : p.bot?.role, p.where && `on ${p.where}`].filter(Boolean).join(" · ") : "Every bot of this topic"}</span>
                </button>
              ); })}
            </div>
          )}
          <textarea ref={box} rows={1} value={text} disabled={away} onChange={(e) => { setText(e.target.value); at.onSelect(e); }} onSelect={at.onSelect}
            placeholder={away ? `${got[0].name} still runs in its old program: move it to DevCat first (Settings → Where it runs)` : room ? `Write in ${room.name}, to ${names}. @ names one or more` : bot.admin && got[0] === people[0] ? "Ask or instruct the team" : `Tell ${got[0].name} what to do`}
            className="max-h-56 w-full resize-none bg-transparent px-1 leading-5 outline-none placeholder:text-faint"
            onPaste={(e) => { const f = [...e.clipboardData.files]; if (f.length && !remote) { e.preventDefault(); void add(f); } }}
            onKeyDown={(e) => { if (!at.onKey(e) && e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void send(); } }} />
          <div className="flex items-center gap-1.5">
            {named ? <span className="min-w-0 truncate px-1 text-xs text-accent" title="Who gets this message: the bots it mentions">To: {names}</span> : people.length > 1 && (
              <select value={to} onChange={(e) => setTo(e.target.value)} title="Who gets this message" className="h-6 rounded-full border border-line bg-transparent px-2 text-xs text-muted outline-none hover:text-fg">
                <option value="">To: {bot.name}</option>
                {room && crew.length > 1 && <option value={ALL}>To: all bots</option>}
                {people.slice(1).map((p) => <option key={p.key} value={p.key}>To: {p.name}{!p.bot || (p.computer && p.computer !== computer) ? ` (on ${p.where})` : ""}</option>)}
              </select>
            )}
            {!remote && <button title="Attach files" className="flex size-6 items-center justify-center rounded text-muted hover:bg-hover hover:text-fg" onClick={() => void pickFiles({ multiple: true }).then((r) => { if (r) setFiles((x) => [...x, ...(Array.isArray(r) ? r : [r])]); })}><Paperclip className="size-3.5" /></button>}
            <span className="flex-1" />
            {far.length > 0 && <span className="min-w-0 truncate text-[11px] text-faint" title="Its answer comes back here">{far.map((p) => p.name).join(", ")}: sent when {[...new Set(far.map((p) => p.where))].join(" and ")} is connected</span>}
            {got.length === 1 && !!got[0].bot?.queued && <span className="text-[11px] text-faint">{got[0].bot.queued} waiting</span>}
            <button title="Send (Enter)" disabled={away || (!text.trim() && !files.length) || (remote && files.length > 0)} onClick={() => void send()} className="flex size-7 items-center justify-center rounded-full bg-accent text-accent-fg disabled:opacity-40"><ArrowUp className="size-4" /></button>
          </div>
        </div>
      </div>
    </div>
  );
}
