// What the DevCat Agent chat's own slash commands open (`/model`, `/resume`, `/cost`, `/help`).
import clsx from "clsx";
import { Check, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Dialog, Spinner } from "../../components/ui";
import { api, errMsg } from "../../lib/api";
import type { AgentModel } from "../../lib/types";
import { fmtCost } from "../claude/util";
import { relTime } from "../files/format";
import { composing, leftOver } from "./keys";
import { chatCost, fmtTokens } from "./model";
import type { SlashCommand } from "./slash";
import { resumeChat, setModel, useAgent } from "./store";

/** A list to filter and pick from with the keyboard. */
function PickList<T>({ rows, placeholder, start = "", text, row, onPick, none }: { rows: T[]; placeholder: string; start?: string; text: (r: T) => string; row: (r: T) => ReactNode; onPick: (r: T) => void; none: string }) {
  const [q, setQ] = useState(start);
  const [at, setAt] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const [since] = useState(() => performance.now());
  const shown = useMemo(() => {
    const words = q.toLowerCase().split(/\s+/).filter(Boolean);
    return rows.filter((r) => words.every((w) => text(r).toLowerCase().includes(w)));
  }, [rows, q, text]);
  const sel = Math.min(at, shown.length - 1);
  useEffect(() => { list.current?.querySelector(`[data-n="${sel}"]`)?.scrollIntoView({ block: "nearest" }); }, [sel]);
  const onKey = (e: KeyboardEvent) => {
    if (composing(e.nativeEvent)) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); if (shown.length) setAt((sel + (e.key === "ArrowDown" ? 1 : shown.length - 1)) % shown.length); }
    // (the Enter that opened the list, held down or pressed again at once, picks nothing)
    else if (e.key === "Enter") { e.preventDefault(); if (shown[sel] && !leftOver(e.nativeEvent, since, performance.now())) onPick(shown[sel]); }
  };
  return (
    <div className="flex flex-col gap-2">
      <label className="flex h-8 items-center gap-2 rounded-md border border-line bg-panel px-2.5 focus-within:border-accent/60">
        <Search className="size-3.5 shrink-0 text-muted" />
        {/* (data-filter: typing here isn't work the dialog asks about before it closes) */}
        <input data-filter autoFocus value={q} onChange={(e) => { setQ(e.target.value); setAt(0); }} onKeyDown={onKey} placeholder={placeholder} aria-label={placeholder} spellCheck={false}
          className="min-w-0 flex-1 bg-transparent text-[12.5px] text-fg outline-none placeholder:text-faint" style={{ outline: "none", boxShadow: "none" }} />
      </label>
      <div ref={list} role="listbox" className="flex max-h-[50vh] flex-col gap-0.5 overflow-y-auto">
        {shown.length ? shown.map((r, n) => (
          <button key={text(r)} data-n={n} role="option" aria-selected={n === sel} onMouseMove={() => setAt(n)} onClick={() => onPick(r)}
            className={clsx("flex w-full min-w-0 items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[12.5px]", n === sel ? "bg-hover text-fg" : "text-muted")}>{row(r)}</button>
        )) : <div className="px-2.5 py-2 text-[12.5px] text-muted">{none}</div>}
      </div>
    </div>
  );
}

const idOf = (m: AgentModel) => m.id;
/** `/model`: the connection's models. */
export function ModelDialog({ tabId, models, typed, onClose }: { tabId: string; models: AgentModel[]; typed: string; onClose: () => void }) {
  const now = useAgent((s) => s.chats[tabId]?.model);
  return (
    <Dialog open onClose={onClose} title="Model for the next messages" width={520}>
      <PickList rows={models} placeholder="Search models" start={typed} text={idOf} none="No model like that on this connection." onPick={(m) => { setModel(tabId, m.id); onClose(); }}
        row={(m) => <>
          <Check className={clsx("size-3.5 shrink-0", m.id === now ? "text-accent" : "opacity-0")} />
          <span className="min-w-0 truncate font-mono">{m.id}</span>
          <span className="ml-auto shrink-0 text-[11.5px] text-faint">{[m.context && `${fmtTokens(m.context)} context`, m.price && `$${m.price.input} in, $${m.price.output} out`].filter(Boolean).join(" · ")}</span>
        </>} />
    </Dialog>
  );
}

type Session = { id: string; title: string; updatedMs: number; messages: number };
const nameOf = (s: Session) => `${s.title} ${s.id}`;
/** `/resume`: this folder's earlier chats, to go on with one in this tab. */
export function ResumeDialog({ tabId, cwd, onClose }: { tabId: string; cwd: string; onClose: () => void }) {
  const here = useAgent((s) => s.chats[tabId]?.sessionId);
  const [list, setList] = useState<Session[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => { api.agentSessions(cwd).then(setList, (e) => setError(errMsg(e))); }, [cwd]);
  const rows = useMemo(() => (list ?? []).filter((s) => s.id !== here), [list, here]);
  const now = Date.now();
  return (
    <Dialog open onClose={onClose} title="Go on with an earlier chat" width={560}>
      {error ? <div role="alert" className="text-[12.5px] text-danger">{error}</div> : !list ? <Spinner className="size-4" /> : (
        <PickList rows={rows} placeholder="Search this folder's chats" text={nameOf} none={rows.length ? "No chat like that." : "No earlier chats in this folder."} onPick={(s) => { onClose(); void resumeChat(tabId, s.id, s.title); }}
          row={(s) => <>
            <span className="min-w-0 truncate text-fg">{s.title}</span>
            <span className="ml-auto shrink-0 text-[11.5px] text-faint">{relTime(new Date(s.updatedMs).toISOString(), now)} · {s.messages} message{s.messages === 1 ? "" : "s"}</span>
          </>} />
      )}
    </Dialog>
  );
}

/** `/cost`: this chat's tokens, and what they cost at the model's list price. */
export function CostDialog({ tabId, models, onClose }: { tabId: string; models: AgentModel[]; onClose: () => void }) {
  const chat = useAgent((s) => s.chats[tabId]);
  if (!chat) return null;
  const u = chat.usage;
  const price = models.find((m) => m.id === chat.model)?.price ?? null;
  const cost = chatCost(u, price);
  const cached = Math.min(u.cache_read_tokens, u.input_tokens);
  const rows: [string, string][] = [
    ["Input", `${fmtTokens(u.input_tokens)} tokens`],
    ["… read from the provider's cache", `${fmtTokens(cached)} (${u.input_tokens ? Math.round((cached / u.input_tokens) * 100) : 0}%)`],
    ["Output", `${fmtTokens(u.output_tokens)} tokens`],
  ];
  return (
    <Dialog open onClose={onClose} title="Cost of this chat" width={420}>
      <div className="flex flex-col gap-3 text-[12.5px]">
        <div className="text-[20px] font-semibold text-fg">{cost !== null ? `≈${fmtCost(cost)}` : "No price known"}</div>
        <div className="flex flex-col gap-1">
          {rows.map(([k, v]) => <div key={k} className="flex justify-between gap-6"><span className="text-muted">{k}</span><span className="text-fg tabular-nums">{v}</span></div>)}
        </div>
        <p className="text-[11.5px] text-faint">{price
          ? `An estimate at ${chat.model}'s list price now: $${price.input.toFixed(2)} in, $${price.output.toFixed(2)} out${price.cacheRead !== null ? `, $${price.cacheRead.toFixed(2)} cached` : ""} per million tokens. Helpers count; a subscription bills differently.`
          : `The connection and OpenRouter's catalog have no price for ${chat.model}.`}</p>
      </div>
    </Dialog>
  );
}

/** `/help`: the commands and the keyboard. */
export function HelpDialog({ commands, shortcuts, onClose }: { commands: SlashCommand[]; shortcuts: string[]; onClose: () => void }) {
  const Row = ({ c }: { c: SlashCommand }) => (
    <div className="flex min-w-0 items-baseline gap-2"><span className="w-52 shrink-0 truncate font-mono text-fg" title={`/${c.name} ${c.argumentHint}`}>/{c.name} <span className="text-faint">{c.argumentHint}</span></span><span className="min-w-0 text-muted">{c.description}{c.replaces ? " (yours, instead of DevCat's)" : ""}</span></div>
  );
  const own = commands.filter((c) => c.own), theirs = commands.filter((c) => !c.own);
  return (
    <Dialog open onClose={onClose} title="Commands and shortcuts" width={640}>
      <div className="flex max-h-[65vh] flex-col gap-4 overflow-y-auto text-[12.5px]">
        <section className="flex flex-col gap-1"><h3 className="mb-1 font-medium text-fg">Commands</h3>{own.map((c) => <Row key={c.name} c={c} />)}</section>
        {theirs.length > 0 && <section className="flex flex-col gap-1"><h3 className="mb-1 font-medium text-fg">Your commands and skills</h3>{theirs.map((c) => <Row key={c.name} c={c} />)}</section>}
        <section className="flex flex-col gap-1"><h3 className="mb-1 font-medium text-fg">Keyboard</h3>{shortcuts.map((s) => <div key={s} className="text-muted">{s}</div>)}</section>
      </div>
    </Dialog>
  );
}
