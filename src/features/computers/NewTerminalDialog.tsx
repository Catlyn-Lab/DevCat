// "New terminal…" on a computer: a folder there (its DevCat projects and recent Claude Code folders
// first, then browsing it) and what to run (a shell, or Claude Code with one of its Claude Code
// connections). The paths and connections are the other computer's: every list is asked of it.
import clsx from "clsx";
import { ArrowUp, Folder, FolderGit2, SquareTerminal } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button, Dialog, Field, Input, Select, Spinner } from "../../components/ui";
import { isRemote } from "../../lib/remotePath";
import type { AiProvider, ClaudeProject, FileEntry, Project } from "../../lib/types";
import { openTab } from "../../store/tabs";
import { callError, computersApi } from "./api";
import { useComputers } from "./store";

/** The folder above `p` (either kind of separator: the other computer may be Windows), null at the top. */
export function parentOf(p: string): string | null {
  const s = p.replace(/[\\/]+$/, "");
  const i = Math.max(s.lastIndexOf("/"), s.lastIndexOf("\\"));
  if (i < 0) return null;
  if (i === 0) return s.length > 1 ? "/" : null;
  const parent = s.slice(0, i);
  return /^[A-Za-z]:$/.test(parent) ? parent + s[i] : parent;
}

const baseName = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

export default function NewTerminalDialog() {
  const c = useComputers((s) => s.newTerminal);
  if (!c) return null;
  return <Body key={c.id} />;
}

function Body() {
  const c = useComputers((s) => s.newTerminal)!;
  const close = () => useComputers.setState({ newTerminal: null });
  const call = <T,>(cmd: string, args?: Record<string, unknown>) => computersApi.call<T>(c.id, cmd, args);
  const [path, setPath] = useState("");
  const [dirs, setDirs] = useState<FileEntry[] | null>(null);
  const [known, setKnown] = useState<string[]>([]);
  const [providers, setProviders] = useState<AiProvider[]>([]);
  const [mode, setMode] = useState<"shell" | "claude">("shell");
  const [providerId, setProviderId] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  // the computer's folders and Claude Code connections, asked once
  useEffect(() => {
    let live = true;
    (async () => {
      try {
        const [home, projects, recent, ai] = await Promise.all([
          call<string | null>("home_dir"),
          call<Project[]>("list_projects").catch(() => [] as Project[]),
          call<ClaudeProject[]>("claude_projects").catch(() => [] as ClaudeProject[]),
          call<AiProvider[]>("ai_providers_list").catch(() => [] as AiProvider[]),
        ]);
        if (!live) return;
        // folders of an SSH session are the computer's own business (it refuses them here)
        const folders = [...projects.flatMap((p) => p.folders ?? []), ...[...recent].sort((a, b) => (b.lastActive ?? "").localeCompare(a.lastActive ?? "")).map((r) => r.cwd)];
        setKnown([...new Set(folders.filter((f) => f && !isRemote(f)))].slice(0, 12));
        const claude = ai.filter((p) => p.kind === "claude");
        setProviders(claude);
        setProviderId(claude.find((p) => p.id === "claude")?.id ?? claude[0]?.id ?? "");
        setPath((p) => p || home || "/");
      } catch (e) {
        if (live) setError(callError(e));
      }
    })();
    return () => { live = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // the folders under `path`
  useEffect(() => {
    if (!path) return;
    let live = true;
    setLoading(true);
    const t = setTimeout(() => {
      call<FileEntry[]>("fs_list", { dir: path, showIgnored: false })
        .then((l) => { if (live) { setDirs(l.filter((e) => e.isDir)); setError(null); } })
        .catch((e) => { if (live) { setDirs(null); setError(callError(e)); } })
        .finally(() => { if (live) setLoading(false); });
    }, 200);
    return () => { live = false; clearTimeout(t); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  const up = useMemo(() => parentOf(path), [path]);
  const start = () => {
    const dir = path.trim();
    if (!dir) return;
    const claude = mode === "claude";
    openTab(
      { type: "terminal", cwd: dir, computer: c.id, computerName: c.name, ...(claude ? { program: "claude", providerId } : {}) },
      `${claude ? "Claude Code" : "Shell"} · ${baseName(dir)} · ${c.name}`,
    );
    close();
  };
  const readonly = c.access === "readonly";

  return (
    <Dialog open onClose={close} title={<span className="flex items-center gap-2"><SquareTerminal className="size-4" />New terminal on {c.name}</span>} width={560}
      footer={<><Button variant="ghost" onClick={close}>Cancel</Button><Button variant="primary" disabled={readonly || !path.trim() || (mode === "claude" && !providerId)} onClick={start}>Open</Button></>}>
      <div className="space-y-3 text-[13px]">
        {readonly && <div className="rounded-md border border-line bg-raised px-3 py-2 text-[12px] text-warn">{c.hostName} paired this computer as read-only, so it can't open or type into terminals. Change it there: DevCat → Mobile → Paired devices → Full access.</div>}
        {known.length > 0 && (
          <div>
            <div className="mb-1 text-xs text-muted">Projects and recent folders on {c.name}</div>
            <div className="flex flex-wrap gap-1.5">
              {known.map((f) => (
                <button key={f} title={f} onClick={() => setPath(f)} className={clsx("flex max-w-[16rem] items-center gap-1 truncate rounded-md border px-2 py-1 text-[12px] hover:bg-hover", path === f ? "border-accent text-fg" : "border-line text-muted")}>
                  <FolderGit2 className="size-3.5 shrink-0" /><span className="truncate">{baseName(f)}</span>
                </button>
              ))}
            </div>
          </div>
        )}
        <Field label={`Folder on ${c.name}`}>
          <div className="flex gap-1.5">
            <Button size="sm" disabled={!up} title="Up one folder" onClick={() => up && setPath(up)}><ArrowUp className="size-3.5" /></Button>
            <Input className="flex-1 font-mono" value={path} onChange={(e) => setPath(e.target.value)} />
          </div>
        </Field>
        <div className="h-44 overflow-y-auto rounded-md border border-line bg-app">
          {loading && !dirs && <div className="flex items-center gap-2 p-3 text-muted"><Spinner className="size-3.5" />Asking {c.name}…</div>}
          {error && <div className="p-3 text-[12px] text-danger">{error}</div>}
          {dirs?.length === 0 && !error && <div className="p-3 text-[12px] text-faint">No folders here.</div>}
          {dirs?.map((d) => (
            <button key={d.path} className="flex w-full items-center gap-2 px-3 py-1 text-left hover:bg-hover" onClick={() => setPath(d.path)}>
              <Folder className="size-3.5 shrink-0 text-muted" /><span className="truncate">{d.name}</span>
            </button>
          ))}
        </div>
        <div className="flex items-center gap-4">
          <label className="flex items-center gap-1.5"><input type="radio" checked={mode === "shell"} onChange={() => setMode("shell")} />Shell</label>
          <label className={clsx("flex items-center gap-1.5", providers.length === 0 && "opacity-50")}>
            <input type="radio" disabled={providers.length === 0} checked={mode === "claude"} onChange={() => setMode("claude")} />Claude Code
          </label>
          {mode === "claude" && providers.length > 0 && (
            <Select className="w-56" value={providerId} onChange={(e) => setProviderId(e.target.value)}>
              {providers.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </Select>
          )}
        </div>
        <p className="text-[11px] text-faint">It runs on {c.name}; its window shows it too, as a background tab. Closing the tab here ends it there: use the tab menu's Detach to leave it running.</p>
      </div>
    </Dialog>
  );
}
