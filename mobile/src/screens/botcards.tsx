// The cards of the user's bots that wait for an answer: a command it asks for, a question, a new bot
// or a changed rule of the Admin. In a chat and under "Needs review" (bots.tsx).
import clsx from "clsx";
import { Ban, Bot as BotIcon, Check, CircleHelp, OctagonX, PencilLine, ShieldQuestion, X } from "lucide-react";
import { useRef, useState, type ReactNode } from "react";
import type { Answer, Bot, Item as Entry, Rule, Told } from "../../../src/features/bots/api";
import { OUTCOME, changes, request } from "../../../src/features/bots/logic";
import { bots, look, useBots } from "../lib/bots";
import { toast, toastErr } from "../lib/store";
import { Btn, IconBtn, Input } from "../ui";

export async function tried(f: () => Promise<unknown>, done?: string): Promise<boolean> {
  try { await f(); if (done) toast(done, "ok"); return true; } catch (e) { toastErr(e); return false; }
}

type CardProps = { item: Entry; readonly: boolean; answer: (a: Answer) => Promise<boolean> };

/** One card that waits for the user, or what became of it. */
export function CardOf({ bot, item, readonly }: { bot: Pick<Bot, "id" | "name">; item: Entry; readonly: boolean }) {
  const answer = async (a: Answer) => {
    const ok = await tried(() => bots.answer(bot.id, item.id, a), a.decision === "cancel" ? "Cancelled: nothing is done" : `${bot.name} has your answer`);
    await look();
    return ok;
  };
  const p = { item, readonly, answer };
  return item.kind === "approval" ? <Approval {...p} /> : item.kind === "question" ? <Question {...p} /> : item.kind === "draft" ? <Draft {...p} /> : item.kind === "change" ? <Change {...p} /> : null;
}

/** Sets the card aside: nothing runs, and the bot isn't woken for it. */
function CancelBtn({ busy, onClick }: { busy: boolean; onClick: () => void }) {
  return useBots((s) => s.cancels) ? <Btn size="sm" variant="ghost" block disabled={busy} onClick={onClick}><Ban className="size-4" />Cancel, not needed</Btn> : null;
}

function Outcome({ item: i }: { item: Entry }) {
  const yes = i.state === "allowed" || i.state === "answered";
  return <div className={clsx("flex items-center gap-1.5 text-[12.5px]", yes ? "text-ok" : "text-faint")}>{yes ? <Check className="size-4" /> : <X className="size-4" />}{OUTCOME[i.state]}</div>;
}

/** A card: what it asks, then the buttons (`yes`, more in `children`) or how it was answered. */
function Ask({ item: i, readonly, answer, icon, title, body, yes, no, why, more }: CardProps & { icon: ReactNode; title: ReactNode; body?: ReactNode; yes: string; no: string; why: string; more?: (busy: boolean, go: (a: Answer) => void) => ReactNode }) {
  const [busy, setBusy] = useState(false);
  const [refusing, setRefusing] = useState(false);
  const [note, setNote] = useState("");
  // a tap meant for what was there before the card can't answer it
  const shown = useRef(Date.now());
  const go = async (a: Answer) => { if (Date.now() - shown.current < 500) return; setBusy(true); await answer(a); setBusy(false); };
  const open = i.state === "open";
  return (
    <div className={clsx("flex flex-col gap-2.5 rounded-xl border p-3", open ? "border-warn/50 bg-warn/[0.07]" : "border-line bg-raised")}>
      <div className="flex items-start gap-2 text-[14px] font-semibold"><span className="mt-0.5 shrink-0">{icon}</span><span className="selectable min-w-0 break-words">{title}</span></div>
      {body}
      {!open ? <Outcome item={i} /> : readonly ? <div className="text-[12px] text-faint">Answer it on the computer or on a phone with full access.</div> : refusing ? (
        <div className="flex gap-2"><Input autoFocus value={note} placeholder={why} onChange={(e) => setNote(e.target.value)} /><Btn loading={busy} onClick={() => void go({ decision: "deny", note: note.trim() })}>Send</Btn><IconBtn label="Back" className="self-center" onClick={() => setRefusing(false)}><X className="size-4" /></IconBtn></div>
      ) : (
        <div className="flex flex-col gap-2">
          <div className="flex gap-2"><Btn variant="primary" className="flex-1" loading={busy} onClick={() => void go({ decision: "allow" })}>{yes}</Btn><Btn className="flex-1" disabled={busy} onClick={() => setRefusing(true)}>{no}</Btn></div>
          {more?.(busy, (a) => void go(a))}
          <CancelBtn busy={busy} onClick={() => void go({ decision: "cancel" })} />
        </div>
      )}
    </div>
  );
}

function Approval(p: CardProps) {
  const d = p.item.data;
  const { title, code, plain } = request(p.item);
  return (
    <Ask {...p} icon={<ShieldQuestion className="size-4 text-warn" />} title={plain ? <><span className="block text-[12px] font-normal text-muted">{p.item.state === "open" ? "May I do this?" : "It asked"}</span>{title}</> : title} yes="Yes" no="No" why="What should it do instead?"
      body={<>{code && <details open={!plain} className="text-[12.5px] text-muted"><summary className="py-1">{d.run || d.tool === "Bash" || d.tool === "shell" ? "The exact command" : "Exactly what it does"}</summary><pre className="selectable mt-1 max-h-56 overflow-auto rounded-lg border border-line bg-app px-2.5 py-2 font-mono text-[12px] break-words whitespace-pre-wrap text-fg">{code}</pre></details>}{d.why && <div className="text-[12px] text-muted">It asks because {d.why}</div>}</>}
      more={(busy, go) => d.always && <Btn block disabled={busy} onClick={() => go({ decision: "always" })}>Yes, for this whole task</Btn>} />
  );
}

export function RuleList({ rules }: { rules: Rule[] }) {
  const groups = [["auto", "Does by itself", <Check key="i" className="size-4 text-ok" />], ["ask", "Asks you first", <ShieldQuestion key="i" className="size-4 text-warn" />], ["never", "Never does", <OctagonX key="i" className="size-4 text-danger" />]] as const;
  return (
    <div className="space-y-2.5">{groups.map(([kind, label, icon]) => {
      const list = rules.filter((r) => r.kind === kind);
      return list.length > 0 && <div key={kind}><div className="flex items-center gap-1.5 text-[13px] font-semibold">{icon}{label}</div><ul className="selectable mt-1 space-y-1 pl-[22px] text-[13px] text-muted">{list.map((r, n) => <li key={n}>{r.text}</li>)}</ul></div>;
    })}</div>
  );
}

function Draft(p: CardProps) {
  const b = p.item.data.bot as Bot;
  return (
    <Ask {...p} icon={<BotIcon className="size-4 text-accent" />} title={`New bot: ${b.name}`} yes={`Create ${b.name}`} no="Change…" why="What should be different?"
      body={<><div className="selectable text-[13.5px]">{b.role}</div><RuleList rules={b.rules} />{b.plans?.length > 0 && <div className="text-[12.5px] text-muted">By the clock: {b.plans.map((x) => x.text).join("; ")}</div>}{b.instructions && <details className="text-[12.5px] text-muted"><summary>How it works</summary><div className="selectable mt-1 whitespace-pre-wrap">{b.instructions}</div></details>}</>} />
  );
}

function Change(p: CardProps) {
  const d = p.item.data as { bot: string; what: string; before: Told; after: Told };
  return (
    <Ask {...p} icon={<PencilLine className="size-4 text-accent" />} title={`${d.bot}: ${d.what}`} yes="Yes, change it" no="No" why="What should be different?"
      body={<div className="selectable space-y-1">{changes(d.before, d.after).map((c, n) => (
        <div key={n} className={clsx("rounded-lg px-2.5 py-1.5 text-[12.5px] break-words whitespace-pre-wrap", c.sign === "-" ? "bg-danger/10" : "bg-ok/10")}><span className={c.sign === "-" ? "text-danger" : "text-ok"}>{c.sign} </span><span className="text-muted">{c.label}: </span>{c.text}</div>
      ))}</div>} />
  );
}

type Q = { question: string; multiSelect?: boolean; options?: { label: string; description?: string }[] };
function Question({ item: i, readonly, answer }: CardProps) {
  const qs: Q[] = i.data.questions ?? [];
  const [picked, setPicked] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const shown = useRef(Date.now());
  const open = i.state === "open";
  const said: Record<string, string> = i.data.answer?.answers ?? {};
  const go = async (a: Answer) => { if (Date.now() - shown.current < 500) return; setBusy(true); await answer(a); setBusy(false); };
  const one = qs.length === 1 && !qs[0].multiSelect;
  return (
    <div className={clsx("flex flex-col gap-2.5 rounded-xl border p-3", open ? "border-warn/50 bg-warn/[0.07]" : "border-line bg-raised")}>
      <div className="flex items-start gap-2 text-[14px] font-semibold"><CircleHelp className="mt-0.5 size-4 shrink-0 text-info" /><span className="selectable min-w-0">{qs.length === 1 ? qs[0].question : "A few questions"}</span></div>
      {qs.map((q) => (
        <div key={q.question} className="space-y-1.5">
          {qs.length > 1 && <div className="selectable text-[13px]">{q.question}</div>}
          {!open ? <div className="selectable text-[13px] text-muted">{said[q.question] ?? ""}</div> : !readonly && (
            <>
              {q.options?.map((o) => {
                const now = (picked[q.question] ?? "").split(", ").filter(Boolean);
                const on = q.multiSelect ? now.includes(o.label) : picked[q.question] === o.label;
                return (
                  <button key={o.label} disabled={busy} className={clsx("block w-full rounded-lg border px-3 py-2 text-left active:bg-hover disabled:opacity-50", on ? "border-accent bg-accent/10" : "border-line bg-raised")} onClick={() => {
                    if (one) return void go({ answers: { [q.question]: o.label } });
                    setPicked({ ...picked, [q.question]: q.multiSelect ? (on ? now.filter((x) => x !== o.label) : [...now, o.label]).join(", ") : o.label });
                  }}><span className="block text-[13.5px] font-semibold">{o.label}</span>{o.description && <span className="block text-[12px] text-muted">{o.description}</span>}</button>
                );
              })}
              <Input value={picked[q.question] ?? ""} placeholder={q.options?.length ? "Or type an answer" : "Type your answer"} onChange={(e) => setPicked({ ...picked, [q.question]: e.target.value })} />
            </>
          )}
        </div>
      ))}
      {!open ? <Outcome item={i} /> : readonly ? <div className="text-[12px] text-faint">Answer it on the computer or on a phone with full access.</div> : <div className="flex flex-col gap-2"><Btn variant="primary" block disabled={!qs.every((q) => picked[q.question]?.trim())} loading={busy} onClick={() => void go({ answers: picked })}>Answer</Btn><CancelBtn busy={busy} onClick={() => void go({ decision: "cancel" })} /></div>}
    </div>
  );
}
