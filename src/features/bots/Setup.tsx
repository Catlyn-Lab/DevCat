// A bot's page besides its chat: rules, AI accounts, hours and plans, Telegram, where it runs.
import clsx from "clsx";
import { ArrowDown, ArrowUp, Copy, Pause, Play, Plus, Trash2 } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button, Checkbox, IconButton, Input, Select, Spinner, Textarea } from "../../components/ui";
import type { AgentJobSchedule, AiKind } from "../../lib/types";
import { scheduleText, whenNext } from "../agent/schedule";
import { KINDS, loadProviders, openManageProviders, providerLabel, useProviders } from "../claude/providers";
import { MODEL_ALIASES } from "../claude/util";
import { confirmDialog } from "../connections/dialogs";
import { copyText } from "../files/format";
import { botsApi, type Bot, type BotsState, type Planned, type Remind, type Tell, type TelegramSettings } from "./api";
import { REMIND, REMIND_MINUTES, TELL, everyText, hm } from "./logic";
import { RulesView } from "./Rules";
import { act, useBots } from "./store";

const PAGES = ["Rules", "AI accounts", "Hours and plans", "Telegram", "Where it runs"] as const;

export function Setup({ bot, state }: { bot: Bot; state: BotsState }) {
  const [page, setPage] = useState<(typeof PAGES)[number]>("Rules");
  return (
    <div className="h-full overflow-y-auto px-4">
      <div className="mx-auto flex max-w-[740px] flex-col gap-4 py-5">
        <div className="flex flex-wrap gap-1.5">
          {PAGES.map((p) => <button key={p} onClick={() => setPage(p)} className={clsx("rounded-full border px-3 py-1 text-xs", p === page ? "border-accent bg-accent/10 text-fg" : "border-line text-muted hover:text-fg")}>{p}</button>)}
        </div>
        {page === "Rules" ? <RulesView bot={bot} /> : page === "AI accounts" ? <Accounts bot={bot} state={state} /> : page === "Hours and plans" ? <HoursView bot={bot} /> : page === "Telegram" ? <Telegram bot={bot} /> : <Runs bot={bot} state={state} />}
      </div>
    </div>
  );
}

const Section = ({ title, hint, children }: { title: string; hint?: ReactNode; children: ReactNode }) => (
  <section className="flex flex-col gap-2"><div><div className="font-medium">{title}</div>{hint && <div className="text-xs text-muted">{hint}</div>}</div>{children}</section>
);

/** How well DevCat can hold a kind of agent to the rules (rules.rs `guard`). */
const HOLDS: Partial<Record<AiKind, "asks" | "refuses">> = { claude: "asks", agent: "asks", opencode: "refuses", antigravity: "refuses" };

function Accounts({ bot, state }: { bot: Bot; state: BotsState }) {
  const { providers, loaded } = useProviders();
  useEffect(() => { void loadProviders(); }, []);
  const set = (accounts: Bot["accounts"]) => void act(() => botsApi.set(bot.id, { accounts }));
  const move = (n: number, by: number) => { const a = bot.accounts.slice(); [a[n], a[n + by]] = [a[n + by], a[n]]; set(a); };
  const rest = providers.filter((p) => p.kind !== "custom" && !bot.accounts.some((a) => a.provider === p.id));
  const kinds = new Set(bot.accounts.map((a) => providers.find((p) => p.id === a.provider)?.kind).filter(Boolean) as AiKind[]);
  const loose = [...kinds].filter((k) => !HOLDS[k]);
  return (
    <div className="flex flex-col gap-6">
      <Section title="AI accounts" hint="It works with the first one. When that has no tokens left it goes on with the next, by itself, and comes back when the first has tokens again.">
        {!loaded ? <Spinner /> : bot.accounts.length === 0 && <div className="rounded-lg border border-warn/40 bg-warn/10 px-3 py-2 text-xs">Pick at least one account, or it can't work.</div>}
        {bot.accounts.map((a, n) => {
          const p = providers.find((x) => x.id === a.provider);
          const until = state.limits[a.provider];
          return (
            <div key={a.provider} className="flex items-center gap-2 rounded-lg border border-line bg-panel px-2.5 py-2">
              <span className="w-4 text-center text-xs text-faint">{n + 1}</span>
              <div className="flex min-w-0 flex-1 flex-col"><span className="truncate">{p ? providerLabel(p) : "An account that isn't in DevCat any more"}</span>
                <span className={clsx("text-[11px]", until ? "text-danger" : "text-faint")}>{until ? `No tokens until ${hm(until)}` : p ? KINDS[p.kind].label : ""}</span></div>
              <ModelInput value={a.model} kind={p?.kind} own={p?.agent?.model} onChange={(model) => set(bot.accounts.map((x, i) => (i === n ? { ...x, model } : x)))} />
              <IconButton title="Earlier" disabled={n === 0} onClick={() => move(n, -1)}><ArrowUp className="size-3.5" /></IconButton>
              <IconButton title="Later" disabled={n === bot.accounts.length - 1} onClick={() => move(n, 1)}><ArrowDown className="size-3.5" /></IconButton>
              <IconButton title="Take it out" onClick={() => set(bot.accounts.filter((_, i) => i !== n))}><Trash2 className="size-3.5" /></IconButton>
            </div>
          );
        })}
        <div className="flex gap-2">
          <Select value="" onChange={(e) => e.target.value && set([...bot.accounts, { provider: e.target.value, model: "" }])} className="w-72">
            <option value="">Add an account…</option>
            {rest.map((p) => <option key={p.id} value={p.id}>{providerLabel(p)}</option>)}
          </Select>
          <Button variant="ghost" onClick={() => openManageProviders()}>AI connections…</Button>
        </div>
        <span className="text-[11px] text-faint">Claude Code accounts share the conversation: the next one goes on where the last stopped. Another kind of agent gets the end of this chat instead. Check that your plans allow it to be used this way; an API key as the last account always works.</span>
      </Section>
      <Section title="Effort" hint="How long it thinks. Agents that don't know this setting ignore it.">
        <Select className="w-72" value={bot.effort} onChange={(e) => void act(() => botsApi.set(bot.id, { effort: e.target.value }))}>
          {[["", "Default"], ["low", "Low: quick, saves tokens"], ["medium", "Medium"], ["high", "High"], ["xhigh", "Very high"], ["max", "Max"]].map(([v, l]) => <option key={v} value={v}>{l}</option>)}
        </Select>
      </Section>
      <Section title="How freely it works" hint="Its rules hold in every mode.">
        <Select className="w-96" value={bot.mode} onChange={(e) => void act(() => botsApi.set(bot.id, { mode: e.target.value as Bot["mode"] }))}>
          <option value="auto">Auto: works by itself, asks what the rules say</option>
          <option value="careful">Careful: asks before every command</option>
          <option value="readOnly">Read only: looks and answers</option>
        </Select>
        {[...kinds].some((k) => HOLDS[k] === "refuses") && <span className="text-xs text-muted">{[...kinds].filter((k) => HOLDS[k] === "refuses").map((k) => KINDS[k].label).join(" and ")} can't stop to ask in the middle: what your rules make it ask for is refused there, and it asks you in the chat to run it.</span>}
        {loose.length > 0 && (
          <div className="flex flex-col gap-1.5 rounded-lg border border-warn/40 bg-warn/10 px-3 py-2 text-xs">
            <span>DevCat can't hold {loose.map((k) => KINDS[k].label).join(", ")} to the rules: it's only told them, and works in its own careful mode, which may not let it change anything.</span>
            <Checkbox label="Let it run everything (it may then break a rule)" checked={bot.fullAccess} onChange={(fullAccess) => void act(() => botsApi.set(bot.id, { fullAccess }))} />
          </div>
        )}
      </Section>
    </div>
  );
}

function ModelInput({ value, kind, own, onChange }: { value: string; kind?: AiKind; own?: string; onChange: (m: string) => void }) {
  const [t, setT] = useState(value);
  useEffect(() => setT(value), [value]);
  if (kind === "claude") return (
    <Select title="Model" className="w-32" value={value} onChange={(e) => onChange(e.target.value)}>
      {MODEL_ALIASES.map((m) => <option key={m.value} value={m.value}>{m.label}</option>)}
      {value && !MODEL_ALIASES.some((m) => m.value === value) && <option value={value}>{value}</option>}
    </Select>
  );
  return <Input title="Model, as this agent calls it" className="w-40" value={t} placeholder={own || "Default model"} onChange={(e) => setT(e.target.value)} onBlur={() => t.trim() !== value && onChange(t.trim())} onKeyDown={(e) => { if (e.key === "Enter") e.currentTarget.blur(); }} />;
}

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const Days = ({ days, onChange }: { days: number[]; onChange: (d: number[]) => void }) => (
  <div className="flex gap-1">{DAYS.map((d, i) => {
    const on = days.length === 0 || days.includes(i + 1);
    return <button key={d} onClick={() => { const now = days.length === 0 ? [1, 2, 3, 4, 5, 6, 7] : days; const next = on ? now.filter((x) => x !== i + 1) : [...now, i + 1].sort(); onChange(next.length === 7 || next.length === 0 ? [] : next); }} className={clsx("h-6 rounded-full border px-2 text-[11px]", on ? "border-accent/60 bg-accent/10" : "border-line text-faint")}>{d}</button>;
  })}</div>
);
const Time = ({ value, onChange, title }: { value: string; onChange: (v: string) => void; title: string }) => <input type="time" title={title} value={value} onChange={(e) => onChange(e.target.value)} className="h-7 rounded-md border border-line bg-app px-2" />;

function HoursView({ bot }: { bot: Bot }) {
  const h = bot.hours;
  const always = !h.from && !h.to;
  const set = (p: Partial<Bot["hours"]>) => void act(() => botsApi.set(bot.id, { hours: { ...h, ...p } }));
  const [adding, setAdding] = useState(false);
  const plans = (next: Planned[]) => act(() => botsApi.set(bot.id, { plans: next }));
  return (
    <div className="flex flex-col gap-6">
      <Section title="When it may work" hint="For work it starts by itself: plans, and tasks from other bots. When you write to it, it always works.">
        <div className="flex flex-wrap items-center gap-2">
          <Select className="w-44" value={always ? "always" : "hours"} onChange={(e) => set(e.target.value === "always" ? { from: "", to: "" } : { from: "08:00", to: "18:00" })}><option value="always">Day and night</option><option value="hours">Between two times</option></Select>
          {!always && <><Time title="From" value={h.from} onChange={(from) => set({ from })} /><span className="text-muted">to</span><Time title="To" value={h.to} onChange={(to) => set({ to })} /></>}
        </div>
        <Days days={h.days} onChange={(days) => set({ days })} />
      </Section>
      <Section title="Plans" hint="Work it starts by the clock, also when DevCat is closed.">
        {bot.plans.map((p) => (
          <div key={p.id} className="flex items-center gap-2 rounded-lg border border-line bg-panel px-2.5 py-2">
            <Checkbox label="" checked={p.enabled} onChange={(enabled) => void plans(bot.plans.map((x) => (x.id === p.id ? { ...x, enabled } : x)))} />
            <div className="flex min-w-0 flex-1 flex-col"><span className="selectable line-clamp-2">{p.text}</span><span className="text-[11px] text-faint">{scheduleText(p.schedule)}{p.enabled && p.nextMs ? ` · next ${whenNext(p.nextMs)}` : ""}</span></div>
            <IconButton title="Delete this plan" onClick={() => void plans(bot.plans.filter((x) => x.id !== p.id))}><Trash2 className="size-3.5" /></IconButton>
          </div>
        ))}
        {adding ? <PlanForm onCancel={() => setAdding(false)} onAdd={async (p) => { if (await plans([...bot.plans, p])) setAdding(false); }} /> : <Button size="sm" className="self-start" onClick={() => setAdding(true)}><Plus className="size-3.5" />Add a plan</Button>}
      </Section>
    </div>
  );
}

function PlanForm({ onAdd, onCancel }: { onAdd: (p: Planned) => void; onCancel: () => void }) {
  const [text, setText] = useState("");
  const [s, setS] = useState<AgentJobSchedule>({ kind: "daily", time: "09:00", days: [1, 2, 3, 4, 5] });
  return (
    <div className="flex flex-col gap-2 rounded-lg border border-line bg-panel p-3">
      <Textarea autoFocus rows={2} className="!font-sans !text-[13px]" placeholder="What it does then, like: Look at the open pull requests and tell me what waits on me" value={text} onChange={(e) => setText(e.target.value)} />
      <div className="flex flex-wrap items-center gap-2">
        <Select className="w-36" value={s.kind} onChange={(e) => setS(e.target.value === "every" ? { kind: "every", minutes: 60 } : { kind: "daily", time: "09:00", days: [1, 2, 3, 4, 5] })}><option value="daily">At a time</option><option value="every">Again and again</option></Select>
        {s.kind === "daily" ? <><Time title="Time" value={s.time} onChange={(time) => setS({ ...s, time })} /><Days days={s.days} onChange={(days) => setS({ ...s, days })} /></>
          : <Select className="w-36" value={s.minutes} onChange={(e) => setS({ kind: "every", minutes: Number(e.target.value) })}>{[5, 10, 15, 30, 60, 120, 240, 480, 1440].map((m) => <option key={m} value={m}>{scheduleText({ kind: "every", minutes: m })}</option>)}</Select>}
      </div>
      <div className="flex gap-2"><Button variant="primary" disabled={!text.trim() || (s.kind === "daily" && !s.time)} onClick={() => onAdd({ id: "", text: text.trim(), schedule: s, enabled: true, nextMs: null })}>Add</Button><Button onClick={onCancel}>Cancel</Button></div>
    </div>
  );
}

function Reminders({ remind: r, sends, onChange }: { remind: Remind; sends: boolean; onChange: (r: Remind) => void }) {
  const h = r.hours;
  const always = !h.from && !h.to;
  const hours = (p: Partial<Remind["hours"]>) => onChange({ ...r, hours: { ...h, ...p } });
  return (
    <Section title="Reminders" hint="Something that waits for your answer is said again until you answer or cancel it, with a button that opens it on your phone.">
      <Checkbox label="Remind me until I answer" checked={r.on} onChange={(on) => onChange({ ...r, on })} />
      {r.on && !sends && <span className="text-xs text-warn">Questions aren't sent to Telegram, so reminders aren't either.</span>}
      {r.on && (
        <>
          <div className="flex flex-wrap items-center gap-2">
            <Select className="w-44" value={r.minutes} onChange={(e) => onChange({ ...r, minutes: Number(e.target.value) })}>{[...new Set([...REMIND_MINUTES, r.minutes])].sort((a, b) => a - b).map((m) => <option key={m} value={m}>Every {everyText(m)}</option>)}</Select>
            <Select className="w-44" value={always ? "always" : "hours"} onChange={(e) => hours(e.target.value === "always" ? { from: "", to: "" } : { from: REMIND.hours.from, to: REMIND.hours.to })}><option value="always">Day and night</option><option value="hours">Between two times</option></Select>
            {!always && <><Time title="From" value={h.from} onChange={(from) => { if (from) hours({ from }); }} /><span className="text-muted">to</span><Time title="To" value={h.to} onChange={(to) => { if (to) hours({ to }); }} /></>}
          </div>
          <Days days={h.days} onChange={(days) => hours({ days })} />
        </>
      )}
    </Section>
  );
}

function Telegram({ bot }: { bot: Bot }) {
  const t = bot.telegram;
  const now = bot.telegramNow;
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [text, setText] = useState(t.instructions);
  useEffect(() => setText(t.instructions), [t.instructions]);
  const set = (p: Partial<TelegramSettings>) => void act(() => botsApi.set(bot.id, { telegram: { ...t, ...p } }));
  const connect = async () => { setBusy(true); if (await act(() => botsApi.telegramToken(bot.id, token))) setToken(""); setBusy(false); };
  if (!now?.hasToken) return (
    <Section title="Telegram" hint="Talk to this bot in a Telegram chat of its own. Its rules stay the same there, and nobody can change them from Telegram.">
      <ol className="flex list-decimal flex-col gap-1 pl-5 text-xs text-muted"><li>In Telegram, open <b className="text-fg">@BotFather</b> and send <code>/newbot</code>.</li><li>Copy the token it gives you and paste it here. It's kept in this computer's keychain.</li></ol>
      <div className="flex gap-2"><Input type="password" className="flex-1" value={token} placeholder="123456789:AA…" onChange={(e) => setToken(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && token.trim()) void connect(); }} /><Button variant="primary" loading={busy} disabled={!token.trim()} onClick={() => void connect()}>Connect</Button></div>
    </Section>
  );
  return (
    <div className="flex flex-col gap-6">
      <Section title={`Telegram ${t.username}`} hint={t.chat ? `Linked with ${t.chatName}. Only this person is answered.` : "Not linked with you yet."}>
        <Checkbox label="On" checked={t.enabled} onChange={(enabled) => set({ enabled })} />
        {now.problem && <div className="rounded-lg border border-danger/30 bg-danger/10 px-3 py-2 text-xs">{now.problem}</div>}
        {now.asking ? (
          <div className="flex items-center gap-2 rounded-lg border border-warn/50 bg-warn/10 px-3 py-2"><span className="flex-1"><b>{now.asking}</b> sent the code. Is that you?</span><Button variant="primary" onClick={() => void act(() => botsApi.telegramAllow(bot.id, true))}>Yes, link it</Button><Button onClick={() => void act(() => botsApi.telegramAllow(bot.id, false))}>No</Button></div>
        ) : !t.chat && (now.code ? (
          <div className="flex items-center gap-2 rounded-lg border border-line bg-panel px-3 py-2"><span className="flex-1">Send this to {t.username} in Telegram: <code className="selectable">/link {now.code}</code></span><IconButton title="Copy" onClick={() => void copyText(`/link ${now.code}`)}><Copy className="size-3.5" /></IconButton></div>
        ) : <Button className="self-start" onClick={() => void act(() => botsApi.telegramCode(bot.id))}>Show a code to link it</Button>)}
      </Section>
      <Section title="What it sends there">
        <Checkbox label="Its answers" checked={t.sendAnswers} onChange={(sendAnswers) => set({ sendAnswers })} />
        <Checkbox label="Questions, and when it needs you" checked={t.sendQuestions} onChange={(sendQuestions) => set({ sendQuestions })} />
        <Checkbox label="Problems" checked={t.sendProblems} onChange={(sendProblems) => set({ sendProblems })} />
        <Checkbox label="Pictures and files" checked={t.sendFiles} onChange={(sendFiles) => set({ sendFiles })} />
        <Checkbox label="A button that opens it in DevCat on your phone" checked={t.sendLink ?? true} onChange={(sendLink) => set({ sendLink })} />
        <div className="flex flex-wrap items-center gap-2 text-xs text-muted">Quiet between<Time title="Quiet from" value={t.quietFrom} onChange={(quietFrom) => set({ quietFrom })} />and<Time title="Quiet to" value={t.quietTo} onChange={(quietTo) => set({ quietTo })} />(only questions come then)</div>
      </Section>
      <Reminders remind={t.remind ?? REMIND} sends={t.sendQuestions} onChange={(remind) => set({ remind })} />
      <Section title="What you can do from there">
        <Checkbox label="Give it work" checked={t.allowMessages} onChange={(allowMessages) => set({ allowMessages })} />
        <Checkbox label="Say yes or no when it asks" checked={t.allowApprovals} onChange={(allowApprovals) => set({ allowApprovals })} />
      </Section>
      <Section title="Special instructions for Telegram">
        <Textarea rows={3} className="!font-sans !text-[13px]" value={text} placeholder="Like: answer in Indonesian, two sentences at most" onChange={(e) => setText(e.target.value)} onBlur={() => text !== t.instructions && set({ instructions: text })} />
      </Section>
      <Button variant="danger" className="self-start" onClick={() => void confirmDialog({ title: "Disconnect Telegram", message: "The token is deleted from this computer and the chat is unlinked.", confirmLabel: "Disconnect", danger: true }).then((ok) => { if (ok) void act(() => botsApi.telegramRemove(bot.id)); })}>Disconnect</Button>
    </div>
  );
}


function Runs({ bot, state }: { bot: Bot; state: BotsState }) {
  const own = state.settings.notifyBots[bot.id];
  const setOwn = (v: string) => { const notifyBots = { ...state.settings.notifyBots }; if (v) notifyBots[bot.id] = v as Tell; else delete notifyBots[bot.id]; void act(() => botsApi.settings({ notifyBots })); };
  return (
    <div className="flex flex-col gap-6">
      <Section title="Where it runs">
        <dl className="selectable grid grid-cols-[110px_1fr] gap-y-1 text-xs"><dt className="text-muted">Computer</dt><dd>this one</dd><dt className="text-muted">Project</dt><dd>{bot.project}</dd><dt className="text-muted">Folder</dt><dd>{bot.folder}</dd></dl>
        <Checkbox label="Bots start with this computer and go on when DevCat is closed" checked={state.settings.keepAlive} onChange={(keepAlive) => void act(() => botsApi.settings({ keepAlive }))} />
        <span className="pl-5 text-[11px] text-faint">{state.settings.keepAlive ? (state.keptAlive ? "On. While the computer sleeps they wait." : "Starts with your first bot.") : "They go on when you close DevCat, but don't come back by themselves after a restart."}</span>
      </Section>
      {bot.service && <OldProgram bot={bot} />}
      <Section title="Notifications on your phone" hint="For this bot. The setting for all bots is behind the bell above the list.">
        <Select className="w-72" value={own ?? ""} onChange={(e) => setOwn(e.target.value)}><option value="">As for all bots ({TELL.find(([v]) => v === state.settings.notify)?.[1]})</option>{TELL.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</Select>
      </Section>
      <div className="flex gap-2">
        <Button onClick={() => void act(() => botsApi.pause(null, bot.id, !bot.paused))}>{bot.paused ? <Play className="size-3.5" /> : <Pause className="size-3.5" />}{bot.paused ? "Switch it on" : "Switch it off"}</Button>
        {!bot.admin && <Button variant="danger" onClick={() => void confirmDialog({ title: `Delete ${bot.name}`, message: `Its chat, rules and plans are deleted.${bot.service ? " Its old program isn't touched." : ""} This can't be undone.`, confirmLabel: "Delete", danger: true }).then((ok) => { if (ok) void act(() => botsApi.remove(null, bot.id), `${bot.name} is deleted`); })}><Trash2 className="size-3.5" />Delete</Button>}
      </div>
    </div>
  );
}

function OldProgram({ bot }: { bot: Bot }) {
  const [s, setS] = useState<{ running: boolean; label: string; path: string } | null>(null);
  const [busy, setBusy] = useState("");
  const read = () => botsApi.service(bot.id).then(setS, () => setS(null));
  useEffect(() => { void read(); }, [bot.id, bot.service?.stage]); // eslint-disable-line react-hooks/exhaustive-deps
  const run = async (name: string, f: () => Promise<unknown>, done?: string) => { setBusy(name); await act(f, done); await read(); setBusy(""); };
  const moved = bot.service!.stage === "moved";
  const step = (n: number, done: boolean, title: string, text: string, action: ReactNode) => (
    <div className="flex items-start gap-2.5 rounded-lg border border-line bg-panel px-3 py-2">
      <span className={clsx("mt-0.5 flex size-4.5 shrink-0 items-center justify-center rounded-full text-[10px]", done ? "bg-ok/20 text-ok" : "bg-raised text-muted")}>{done ? "✓" : n}</span>
      <div className="flex min-w-0 flex-1 flex-col"><span>{title}</span><span className="text-xs text-muted">{text}</span></div>{action}
    </div>
  );
  const copied = bot.history.length > 1;
  return (
    <Section title="Its old program" hint={<span className="selectable">{bot.service!.label} {s ? (s.running ? "is running" : "isn't running") : ""}. You can stop after any step, and go back.</span>}>
      {step(1, true, "Connected", "DevCat shows it. Nothing of it changed.", !moved && <Button size="sm" loading={busy === "power"} onClick={() => void run("power", () => botsApi.servicePower(bot.id, !s?.running))}>{s?.running ? "Stop it" : "Start it"}</Button>)}
      {step(2, copied, "Copy its rules", "The Admin reads its files and shows you what it found, to say yes to. It never opens passwords.", <Button size="sm" loading={busy === "copy"} onClick={() => void run("copy", () => botsApi.copyRules(bot.id), "The Admin is reading its files: look in its chat")}>Copy</Button>)}
      {step(3, moved, moved ? "DevCat does its work" : "Let DevCat do its work", moved ? "The old program is stopped and stays off." : "The old program is stopped and stays off. Look over its rules and accounts first.", moved
        ? <Button size="sm" loading={busy === "take"} onClick={() => void run("take", () => botsApi.serviceTake(bot.id, false), "The old program does it again")}>Give it back</Button>
        : <Button size="sm" variant="primary" loading={busy === "take"} onClick={() => void confirmDialog({ title: `Move ${bot.name} to DevCat`, message: `The program ${bot.service!.label} is stopped and switched off. You can give the work back to it at any time.`, confirmLabel: "Move it" }).then((ok) => { if (ok) void run("take", () => botsApi.serviceTake(bot.id, true), `DevCat does ${bot.name}'s work now`); })}>Move</Button>)}
    </Section>
  );
}

export const botsOf = (project: string) => (s: ReturnType<typeof useBots.getState>) => s.states[""]?.bots.filter((b) => b.projectId === project) ?? [];
