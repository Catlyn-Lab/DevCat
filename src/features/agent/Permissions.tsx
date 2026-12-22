// The Permissions dialog of a DevCat Agent chat (`/permissions`): the rules in effect, which file
// each is from, and what the user can do about it. Rules are Claude Code's (crates/harness/src/rules.rs).
import clsx from "clsx";
import { TriangleAlert } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Button, Dialog, Spinner } from "../../components/ui";
import { api, errMsg } from "../../lib/api";
import type { AgentPermissionRule, AgentPermissions } from "../../lib/types";
import { useAgent } from "./store";

const EFFECTS = [
  { id: "deny", title: "Never", hint: "Refused without asking, in every mode" },
  { id: "ask", title: "Always ask", hint: "Asks in every mode" },
  { id: "allow", title: "Allowed", hint: "Runs without asking, except in Plan mode" },
] as const;

export function PermissionsDialog({ tabId, onClose }: { tabId: string; onClose: () => void }) {
  const sessionId = useAgent((s) => s.chats[tabId]?.sessionId ?? null);
  const [data, setData] = useState<AgentPermissions | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const load = useCallback(async () => {
    if (!sessionId) return;
    try { setData(await api.agentPermissions(sessionId)); } catch (e) { setError(errMsg(e)); }
  }, [sessionId]);
  useEffect(() => { void load(); }, [load]);
  const change = async (rules: AgentPermissionRule[], action: "accept" | "decline" | "remove") => {
    if (!sessionId || busy) return;
    setBusy(true);
    setError(null);
    try {
      for (const r of rules) await api.agentPermissionChange(sessionId, r.rule, r.effect, r.source, action);
    } catch (e) {
      setError(errMsg(e));
    }
    await load();
    setBusy(false);
  };
  const waiting = data?.note ? [] : data?.rules.filter((r) => !r.on && !r.problem) ?? [];
  return (
    <Dialog open onClose={onClose} title="Permissions" width={620} footer={<Button onClick={onClose}>Close</Button>}>
      <div className="flex flex-col gap-4 text-[12.5px]">
        <p className="text-muted">
          Rules in Claude Code's format, read from <Mono>~/.claude/settings.json</Mono> and this project's <Mono>.claude/settings.json</Mono> and <Mono>.claude/settings.local.json</Mono>.
          “Always allow” on a command adds one to the last. Commands that could wreck this computer always ask.
        </p>
        {error && <div role="alert" className="flex items-start gap-1.5 text-danger"><TriangleAlert className="mt-0.5 size-3.5 shrink-0" />{error}</div>}
        {!data && !error && <Spinner className="size-4" />}
        {data?.note && <div className="text-muted">{data.note}</div>}
        {data?.problems.map((p) => <div key={p} className="flex items-start gap-1.5 text-warn"><TriangleAlert className="mt-0.5 size-3.5 shrink-0" />{p}</div>)}
        {waiting.length > 0 && (
          <div className="flex items-start gap-3 rounded-lg border border-warn/40 bg-warn/5 px-3 py-2.5">
            <span className="min-w-0 flex-1 text-fg">This project's files allow {waiting.length} thing{waiting.length === 1 ? "" : "s"} without asking. They don't count until you accept them: anyone who can change the project can add one.</span>
            <Button size="sm" disabled={busy} onClick={() => void change(waiting, "accept")}>Accept all</Button>
          </div>
        )}
        {data && data.rules.length === 0 && !data.problems.length && <div className="text-muted">No rules yet. The chat's permission mode decides what asks.</div>}
        {data && EFFECTS.map((e) => {
          const rules = data.rules.filter((r) => r.effect === e.id);
          return rules.length > 0 && (
            <section key={e.id}>
              <h3 className="mb-1.5 flex items-baseline gap-2 font-medium text-fg">{e.title}<span className="text-[11.5px] font-normal text-faint">{e.hint}</span></h3>
              <ul className="divide-y divide-line rounded-lg border border-line">
                {rules.map((r) => <Row key={`${r.source} ${r.rule}`} rule={r} busy={busy} fixed={!!data.note} change={(a) => void change([r], a)} />)}
              </ul>
            </section>
          );
        })}
      </div>
    </Dialog>
  );
}

function Row({ rule: r, busy, fixed, change }: { rule: AgentPermissionRule; busy: boolean; fixed: boolean; change: (action: "accept" | "decline" | "remove") => void }) {
  const chat = r.source === "chat";
  const own = r.source === "local" || r.source === "project";
  return (
    <li className="flex min-h-9 items-center gap-2 px-3 py-1.5">
      <div className="min-w-0 flex-1">
        <div className={clsx("font-mono text-[12px] break-all", r.on && !r.problem ? "text-fg" : "text-faint")}>{r.rule}</div>
        <div className="text-[11px] text-faint">{r.file}{r.problem ? ` · not used: ${r.problem}` : !r.on && !fixed ? " · not accepted yet" : ""}</div>
      </div>
      {own && !fixed && r.effect === "allow" && !r.on && !r.problem && <Button size="sm" disabled={busy} onClick={() => change("accept")}>Accept</Button>}
      {/* the shared file is the project's: DevCat stops using the rule, and leaves the file as it is */}
      {r.source === "project" && !fixed && r.effect === "allow" && r.on && <Button size="sm" variant="ghost" disabled={busy} onClick={() => change("decline")}>Don't use</Button>}
      {(chat || (r.source === "local" && !fixed)) && <Button size="sm" variant="ghost" disabled={busy} aria-label={`Remove ${r.rule}`} onClick={() => change("remove")}>Remove</Button>}
    </li>
  );
}

const Mono = ({ children }: { children: string }) => <span className="font-mono text-[11.5px] text-fg">{children}</span>;
