// "Copy connections from here…" on a paired computer: its connections and projects, without any
// password (src-tauri/src/conn_share.rs). Read only when this opens; nothing is ticked, and only what
// the user ticks is saved. What goes elsewhere than before asks for its password again.
import clsx from "clsx";
import { ArrowRight, KeyRound } from "lucide-react";
import { useEffect, useState } from "react";
import { create } from "zustand";
import { Badge, Button, Checkbox, Dialog, ErrorBox, Select, Spinner } from "../../components/ui";
import { KIND_META, KindIcon } from "../../components/ui/KindIcon";
import { errMsg } from "../../lib/api";
import type { McpAccess } from "../../lib/types";
import { useConnections } from "../../store/connections";
import { useUi } from "../../store/ui";
import { callError, computersApi, type Computer, type SharedChange, type SharedConnection, type SharedDone, type SharedPreview } from "./api";

const useOpen = create<{ from: Computer | null }>(() => ({ from: null }));
export const openCopyConnections = (from: Computer) => useOpen.setState({ from });

const ACCESS: Record<McpAccess, string> = { off: "Off", read: "Read-only", full: "Full" };
const ACTION = {
  new: { label: "New", tone: "ok" },
  update: { label: "Changes", tone: "warn" },
  access: { label: "AI access", tone: "info" },
  same: { label: "Same", tone: "default" },
  blocked: { label: "Can't import", tone: "danger" },
} as const;

type Pick = "default" | "off" | "there";

export function CopyConnectionsDialog() {
  const from = useOpen((s) => s.from);
  return from ? <Body key={from.id} from={from} /> : null;
}

function Body({ from }: { from: Computer }) {
  const [list, setList] = useState<SharedPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [projects, setProjects] = useState<Set<string>>(new Set());
  const [picks, setPicks] = useState<Map<string, Pick>>(new Map());
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<{ connections: SharedDone[]; projects: SharedDone[] } | null>(null);
  const close = () => { if (!busy) useOpen.setState({ from: null }); };

  const pull = () => {
    setError(null);
    setList(null);
    setProjects(new Set());
    setPicks(new Map());
    computersApi.pullConnections(from.id).then(setList, (e) => setError(callError(e)));
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(pull, []);

  const usable = (list?.connections ?? []).filter((c) => c.action !== "same" && c.action !== "blocked");
  // not the AI access rows: ticking one takes the other computer's level (Off to Full in one click)
  const tickable = usable.filter((c) => c.action !== "access" && !picks.has(c.id));
  const rest = (list?.connections ?? []).filter((c) => c.action === "same" || c.action === "blocked");
  const newProjects = (list?.projects ?? []).filter((p) => p.action !== "same");

  const tick = (c: SharedConnection, on: boolean) => {
    setPicks((m) => {
      const next = new Map(m);
      if (on) next.set(c.id, c.action === "access" ? "there" : "default");
      else next.delete(c.id);
      return next;
    });
    // a new project comes with its connection; the user can untick it again
    const p = on && list?.projects.find((x) => x.id === c.project?.[0] && x.action === "new");
    if (p) setProjects((s) => new Set(s).add(p.id));
  };
  const toggleProject = (id: string, on: boolean) => setProjects((s) => {
    const next = new Set(s);
    if (on) next.add(id); else next.delete(id);
    return next;
  });

  const apply = async () => {
    if (!list) return;
    setBusy(true);
    setError(null);
    try {
      const r = await computersApi.applyConnections(list.token, [...projects], [...picks].map(([id, access]) => ({ id, access: access === "default" ? null : access })));
      await useConnections.getState().load();
      setDone(r);
    } catch (e) {
      setError(errMsg(e));
      setList(null);
    } finally {
      setBusy(false);
    }
  };

  const count = projects.size + picks.size;
  const title = `Copy connections from ${from.name}`;
  if (done) return <Result done={done} title={title} onClose={close} />;
  return (
    <Dialog open onClose={close} title={title} width={760}
      footer={<>
        {tickable.length > 0 && <Button variant="ghost" className="mr-auto" disabled={busy} onClick={() => tickable.forEach((c) => tick(c, true))}>Tick all</Button>}
        <Button variant="ghost" disabled={busy} onClick={close}>Cancel</Button>
        {error ? <Button onClick={pull}>Ask again</Button> : <Button variant="primary" loading={busy} disabled={!count} onClick={() => void apply()}>Import{count ? ` ${count}` : ""}</Button>}
      </>}>
      <div className="flex flex-col gap-3 text-[13px]">
        <p className="text-[12px] text-muted">
          Passwords, keys and kubeconfigs stay on {from.name}: enter them here after the import. Check where each connection goes before you tick it.
          Agents don't get a new connection until you turn its AI access on.
        </p>
        {error && <ErrorBox error={error} />}
        {!list && !error && <div className="flex items-center justify-center gap-2 py-8 text-muted"><Spinner />Asking {from.name}…</div>}
        {list && (
          <>
            {newProjects.length > 0 && (
              <Group title="Projects">
                {newProjects.map((p) => (
                  <div key={p.id} className="flex flex-col gap-1 px-2.5 py-2">
                    <div className="flex items-center gap-2">
                      <Checkbox label={p.name} checked={projects.has(p.id)} onChange={(on) => toggleProject(p.id, on)} />
                      <Badge tone={ACTION[p.action].tone}>{ACTION[p.action].label}</Badge>
                    </div>
                    <Changes list={p.changes} />
                  </div>
                ))}
              </Group>
            )}
            {usable.length > 0 && (
              <Group title="Connections">
                {usable.map((c) => <Row key={c.id} c={c} pick={picks.get(c.id)} onTick={(on) => tick(c, on)} onPick={(v) => setPicks((m) => new Map(m).set(c.id, v))} />)}
              </Group>
            )}
            {!usable.length && !newProjects.length && <p className="py-4 text-center text-muted">Nothing new there: this computer has the same connections and projects.</p>}
            {(rest.length > 0 || list.leftOut.length > 0) && (
              <details className="text-[12px] text-muted">
                <summary className="cursor-pointer">Not offered: {rest.length + list.leftOut.length}</summary>
                <ul className="selectable mt-1.5 list-disc space-y-0.5 pl-5 break-words">
                  {rest.map((c) => <li key={c.id}><b>{c.name}</b>: {c.action === "same" ? "the same here" : c.notes.join(" ")}</li>)}
                  {list.leftOut.map((l, i) => <li key={i}><b>{l.name}</b>: {l.why}</li>)}
                </ul>
                {list.leftOut.length > 0 && <p className="mt-1.5">To move everything with its passwords and files, use Settings → Export setup on {from.name}.</p>}
              </details>
            )}
          </>
        )}
      </div>
    </Dialog>
  );
}

function Group({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <div className="text-[11px] font-medium text-muted">{title}</div>
      <div className="divide-y divide-line/60 rounded-md border border-line">{children}</div>
    </div>
  );
}

function Changes({ list }: { list: SharedChange[] }) {
  if (!list.length) return null;
  return (
    <div className="selectable flex flex-col gap-0.5 pl-5 text-[12px]">
      {list.map((c) => (
        <div key={c.field} className="flex flex-wrap items-baseline gap-x-1.5">
          <span className="text-muted">{c.field}:</span>
          <span className="font-mono text-[11.5px] break-all text-muted line-through">{c.from}</span>
          <ArrowRight className="size-3 shrink-0 self-center text-faint" />
          <span className="font-mono text-[11.5px] break-all">{c.to}</span>
        </div>
      ))}
    </div>
  );
}

function Row({ c, pick, onTick, onPick }: { c: SharedConnection; pick: Pick | undefined; onTick: (on: boolean) => void; onPick: (p: Pick) => void }) {
  const via = [c.tunnel && `SSH ${c.tunnel}`, c.network && `through ${c.network}`].filter(Boolean).join(" · ");
  const facts = [c.user && `user ${c.user}`, c.database && `database ${c.database}`, c.sslMode && `SSL ${c.sslMode}`, c.readOnly && "read-only", c.project && `project ${c.project[1]}`].filter(Boolean).join(" · ");
  const stays = c.accessOff ? "Off" : `${ACCESS[c.here ?? "off"]} (as here)`;
  return (
    <div className={clsx("flex flex-col gap-1 px-2.5 py-2", pick && "bg-accent/5")}>
      <div className="flex items-center gap-2">
        <Checkbox label={c.name} checked={!!pick} onChange={onTick} />
        <KindIcon kind={c.kind} className="size-3.5 shrink-0" />
        <span className="text-[11.5px] text-muted">{KIND_META[c.kind].label}</span>
        <span className="flex-1" />
        <Badge tone={ACTION[c.action].tone}>{ACTION[c.action].label}</Badge>
      </div>
      <div className="selectable pl-5 font-mono text-[12px] break-all">{c.address}</div>
      {via && <div className="selectable pl-5 text-[12px] break-all">{via}</div>}
      {facts && <div className="pl-5 text-[12px] break-words text-muted">{facts}</div>}
      {c.options.length > 0 && <div className="selectable pl-5 text-[12px] break-all text-muted">{c.options.map(([k, v]) => `${k}: ${v}`).join(" · ")}</div>}
      <Changes list={c.changes} />
      {c.action === "access" && <Changes list={[{ field: "AI access", from: ACCESS[c.here ?? "off"], to: ACCESS[c.there] }]} />}
      {c.passwordAgain && <div className="flex items-center gap-1.5 pl-5 text-[12px] text-warn"><KeyRound className="size-3 shrink-0" />It connects elsewhere or differently: the password saved here is deleted, and you enter it again.</div>}
      {c.notes.map((n) => <div key={n} className="pl-5 text-[12px] break-words text-muted">{n}</div>)}
      {pick && c.action !== "access" && (
        <label className="flex items-center gap-2 pl-5 text-[12px] text-muted">
          AI / MCP access here
          <Select className="w-52!" value={pick} onChange={(e) => onPick(e.target.value as Pick)}>
            <option value="default">{stays}</option>
            {!c.accessOff && c.here !== "off" && <option value="off">Off</option>}
            {c.there !== "off" && (c.accessOff || c.there !== c.here) && <option value="there">{ACCESS[c.there]} (as there)</option>}
          </Select>
        </label>
      )}
    </div>
  );
}

function Result({ done, title, onClose }: { done: { connections: SharedDone[]; projects: SharedDone[] }; title: string; onClose: () => void }) {
  const failed = [...done.projects, ...done.connections].filter((d) => d.error);
  const ask = done.connections.filter((d) => d.needsPassword);
  const saved = done.connections.filter((d) => !d.error).length;
  return (
    <Dialog open onClose={onClose} title={title} width={520} footer={<Button variant="primary" onClick={onClose}>Close</Button>}>
      <div className="flex flex-col gap-3 text-[13px]">
        <p>{saved === 1 ? "1 connection was imported." : `${saved} connections were imported.`}</p>
        {failed.map((d) => <div key={d.id} className="rounded-md border border-warn/30 bg-warn/10 p-2 text-[12px] break-words"><b>{d.name}</b>: {d.error}</div>)}
        {ask.length > 0 && (
          <div className="flex flex-col gap-1.5">
            <div className="text-[12px] text-muted">These have no password on this computer yet:</div>
            {ask.map((d) => (
              <div key={d.id} className="flex items-center justify-between gap-2">
                <span className="truncate">{d.name}</span>
                <Button size="sm" onClick={() => { onClose(); useUi.getState().openConnectionDialog(d.id); }}><KeyRound className="size-3.5" />Enter password…</Button>
              </div>
            ))}
          </div>
        )}
      </div>
    </Dialog>
  );
}
