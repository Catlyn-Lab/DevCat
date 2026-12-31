// What a bot is told: its job, how it works, and its rules in three groups. A rule with commands
// (Claude Code's permission rules) is held by DevCat; one without is only told to the bot.
import clsx from "clsx";
import { Check, OctagonX, Plus, RotateCcw, ShieldQuestion, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Button, IconButton, Input, Textarea } from "../../components/ui";
import { botsApi, type Bot, type Rule, type RuleKind, type Told } from "./api";
import { act } from "./store";

export const GROUPS: { kind: RuleKind; label: string; hint: string; icon: typeof Check; tone: string }[] = [
  { kind: "auto", label: "Does by itself", hint: "Without asking you.", icon: Check, tone: "text-ok" },
  { kind: "ask", label: "Asks you first", hint: "It waits for your yes, here or on the phone.", icon: ShieldQuestion, tone: "text-warn" },
  { kind: "never", label: "Never does", hint: "Refused, whatever anyone tells it.", icon: OctagonX, tone: "text-danger" },
];

export function RuleLists({ rules }: { rules: Rule[] }) {
  return (
    <div className="flex flex-col gap-2">
      {GROUPS.map((g) => {
        const list = rules.filter((r) => r.kind === g.kind);
        return list.length > 0 && (
          <div key={g.kind} className="flex flex-col gap-0.5">
            <span className="flex items-center gap-1.5 text-xs font-medium"><g.icon className={clsx("size-3.5", g.tone)} />{g.label}</span>
            <ul className="selectable flex flex-col gap-0.5 pl-5 text-xs text-muted">{list.map((r, n) => <li key={n}>{r.text}</li>)}</ul>
          </div>
        );
      })}
    </div>
  );
}

const told = (b: Bot): Told => ({ name: b.name, role: b.role, instructions: b.instructions, rules: b.rules });

export function RulesView({ bot }: { bot: Bot }) {
  const [t, setT] = useState<Told>(() => told(bot));
  const [busy, setBusy] = useState(false);
  const saved = JSON.stringify(told(bot));
  // (the Admin's change came in, or it was saved: show it)
  useEffect(() => setT(told(bot)), [bot.id, saved]); // eslint-disable-line react-hooks/exhaustive-deps
  const dirty = JSON.stringify(t) !== saved;
  const setRule = (r: Rule, p: Partial<Rule>) => setT({ ...t, rules: t.rules.map((x) => (x === r ? { ...x, ...p } : x)) });
  const save = async () => { setBusy(true); await act(() => botsApi.change(bot.id, { ...t, rules: t.rules.map((r) => ({ ...r, patterns: r.patterns.map((p) => p.trim()).filter(Boolean) })) }, "Edited its rules"), "Saved"); setBusy(false); };
  return (
    <div className="flex flex-col gap-5">
      <section className="flex flex-col gap-3">
        {!bot.admin && <label className="flex flex-col gap-1 text-xs text-muted">Name<Input value={t.name} maxLength={40} onChange={(e) => setT({ ...t, name: e.target.value })} className="w-64" /></label>}
        <label className="flex flex-col gap-1 text-xs text-muted">What it's responsible for<Textarea rows={2} className="!font-sans !text-[13px]" value={t.role} onChange={(e) => setT({ ...t, role: e.target.value })} /></label>
        <label className="flex flex-col gap-1 text-xs text-muted">How it works (special instructions)<Textarea rows={5} className="!font-sans !text-[13px]" value={t.instructions} placeholder="What it reads first, how it checks its work, how it reports" onChange={(e) => setT({ ...t, instructions: e.target.value })} /></label>
      </section>
      {GROUPS.map((g) => (
        <section key={g.kind} className="flex flex-col gap-1.5">
          <div className="flex items-center gap-2"><g.icon className={clsx("size-4", g.tone)} /><span className="font-medium">{g.label}</span><span className="text-xs text-faint">{g.hint}</span></div>
          {t.rules.filter((r) => r.kind === g.kind).map((r, n) => (
            <div key={r.id || n} className="flex flex-col gap-1.5 rounded-lg border border-line bg-panel p-2">
              <div className="flex items-center gap-1.5">
                <input value={r.text} onChange={(e) => setRule(r, { text: e.target.value })} className="min-w-0 flex-1 bg-transparent px-1 outline-none" placeholder="In a sentence" autoFocus={!r.text} />
                <select title="Move it to another group" value={r.kind} onChange={(e) => setRule(r, { kind: e.target.value as RuleKind })} className="h-6 rounded border border-line bg-app px-1 text-xs text-muted">
                  {GROUPS.map((x) => <option key={x.kind} value={x.kind}>{x.label}</option>)}
                </select>
                <IconButton title="Remove this rule" onClick={() => setT({ ...t, rules: t.rules.filter((x) => x !== r) })}><Trash2 className="size-3.5" /></IconButton>
              </div>
              <input value={r.patterns.join(", ")} onChange={(e) => setRule(r, { patterns: e.target.value ? e.target.value.split(/,\s*/) : [] })} title="Commands and tools DevCat checks this rule by, like Bash(git push:*) or Edit(infra/**). Empty: the bot is only told."
                placeholder={g.kind === "auto" ? "Commands it may always run, like Bash(npm test:*) (optional)" : "Commands DevCat holds it to, like Bash(git push:*). Empty: it's only told"} className="bg-transparent px-1 font-mono text-[11px] text-muted outline-none placeholder:text-faint" />
            </div>
          ))}
          <Button size="sm" variant="ghost" className="self-start" onClick={() => setT({ ...t, rules: [...t.rules, { id: "", kind: g.kind, text: "", patterns: [] }] })}><Plus className="size-3.5" />Add</Button>
        </section>
      ))}
      {dirty && (
        <div className="solid sticky bottom-0 flex items-center gap-2 rounded-lg border border-accent/50 bg-panel px-3 py-2 shadow-lg">
          <span className="flex-1 text-xs text-muted">Not saved yet. It counts from the next step the bot takes.</span>
          <Button onClick={() => setT(told(bot))}>Discard</Button>
          <Button variant="primary" loading={busy} disabled={t.rules.some((r) => !r.text.trim()) || !t.name.trim()} onClick={() => void save()}>Save</Button>
        </div>
      )}
      <section className="flex flex-col gap-1">
        <span className="font-medium">Changes</span>
        {bot.history.map((c) => (
          <div key={c.id} className="flex items-center gap-2 border-b border-line/60 py-1.5 text-xs last:border-0">
            <span className="w-32 shrink-0 text-faint">{new Date(c.at).toLocaleString([], { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" })}</span>
            <span className="min-w-0 flex-1 truncate" title={c.what}>{c.what}</span>
            <span className="shrink-0 text-muted">{c.by}</span>
            {c.before.name ? <Button size="sm" variant="ghost" title="Put everything back to how it was before this change" onClick={() => void act(() => botsApi.undo(bot.id, c.id), "Undone")}><RotateCcw className="size-3" />Undo</Button> : <span className="w-14" />}
          </div>
        ))}
      </section>
    </div>
  );
}
