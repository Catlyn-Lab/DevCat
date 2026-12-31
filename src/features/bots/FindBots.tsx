// Bots that already run on this computer without DevCat (login services): show them, and take one
// into a project. Connecting changes nothing of it; the next steps are on the bot's page.
import { Radar } from "lucide-react";
import { useEffect, useState } from "react";
import { Badge, Button, Dialog, Input, Select, Spinner } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { useConnections } from "../../store/connections";
import { basename } from "../files/format";
import { botsApi, type Found } from "./api";
import { act, firstAccounts, loadState, openBot, useBots } from "./store";

const nameOf = (f: Found) => f.label.split(".").pop()!.replace(/\.service$|[-_]?bot$/g, "") || f.label;

export function FindBotsDialog() {
  const open = useBots((s) => s.finding);
  const [list, setList] = useState<Found[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => { if (open) { setList(null); setError(null); botsApi.find().then(setList, (e) => setError(errMsg(e))); } }, [open]);
  return (
    <Dialog open={open} onClose={() => useBots.setState({ finding: false })} title="Bots on this computer" width={640}>
      <div className="flex flex-col gap-3">
        <span className="text-xs text-muted">Programs that start when you log in and look like bots. DevCat reads where they are and the names of their settings, never the values.</span>
        {error ? <span className="text-danger">{error}</span> : !list ? <Spinner /> : list.length === 0 ? <div className="flex flex-col items-center gap-2 py-6 text-xs text-faint"><Radar className="size-6" />None found on this computer.</div> : list.map((f) => <Row key={f.label} found={f} />)}
      </div>
    </Dialog>
  );
}

function Row({ found: f }: { found: Found }) {
  const projects = useConnections((s) => s.projects);
  const focus = useConnections((s) => s.focusProjectId);
  const [on, setOn] = useState(false);
  const [name, setName] = useState(nameOf(f));
  const [project, setProject] = useState(focus ?? projects.find((p) => p.folders?.some((d) => f.folder.startsWith(d)))?.id ?? "");
  const [busy, setBusy] = useState(false);
  const connect = async () => {
    setBusy(true);
    await act(async () => {
      let p = projects.find((x) => x.id === project);
      if (!p) p = await useConnections.getState().saveProject({ name: basename(f.folder), folders: [f.folder] });
      const folder = p.folders?.[0] ?? f.folder;
      if (!p.folders?.length) p = await useConnections.getState().saveProject({ ...p, folders: [folder] });
      await botsApi.admin({ projectId: p.id, project: p.name, folder, accounts: await firstAccounts() });
      const b = await botsApi.connect(f, name.trim(), { projectId: p.id, project: p.name, folder });
      await loadState();
      useBots.setState({ finding: false });
      openBot(b, null, "setup");
    }, `${name.trim()} is in DevCat. Its program goes on as before.`);
    setBusy(false);
  };
  return (
    <div className="flex flex-col gap-2 rounded-lg border border-line bg-panel p-3">
      <div className="flex items-center gap-2"><span className="min-w-0 flex-1 truncate font-medium">{f.label}</span><Badge tone={f.running ? "ok" : "default"}>{f.running ? "running" : "not running"}</Badge>{f.known ? <Badge>in DevCat</Badge> : !on && <Button size="sm" onClick={() => setOn(true)}>Show it in DevCat</Button>}</div>
      <div className="selectable flex flex-col text-[11px] text-faint"><span className="truncate" title={f.command}>{f.command}</span><span>{f.folder}</span>{f.ruleFiles.length > 0 && <span>Rules in {f.ruleFiles.map(basename).join(", ")}</span>}</div>
      {on && (
        <div className="flex flex-wrap items-end gap-2">
          <label className="flex flex-col gap-1 text-xs text-muted">Name<Input className="w-40" value={name} onChange={(e) => setName(e.target.value)} /></label>
          <label className="flex flex-col gap-1 text-xs text-muted">Project<Select className="w-52" value={project} onChange={(e) => setProject(e.target.value)}><option value="">New: {basename(f.folder)}</option>{projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}</Select></label>
          <Button variant="primary" loading={busy} disabled={!name.trim() || !f.folder} onClick={() => void connect()}>Connect</Button>
        </div>
      )}
    </div>
  );
}
