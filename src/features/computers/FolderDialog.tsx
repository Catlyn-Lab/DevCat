// "Browse folders…" on a computer: pick a folder there for the Computers sidebar. The folders are the
// other computer's: each list is asked of it.
import { ArrowUp, Folder, FolderOpen } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button, Dialog, Field, Input, Spinner } from "../../components/ui";
import type { FileEntry } from "../../lib/types";
import { callError, computersApi, type Computer } from "./api";
import { parentOf } from "./running";
import { useComputers } from "./store";
import { useRemoteWorkspace, useRemoteWorkspaces } from "./workspaces";

export default function FolderDialog() {
  const c = useComputers((s) => s.browsing);
  if (!c) return null;
  return <Body key={c.id} c={c} />;
}

function Body({ c }: { c: Computer }) {
  const close = () => useComputers.setState({ browsing: null });
  const current = useRemoteWorkspace(c.id).cwd;
  const [path, setPath] = useState(current ?? "");
  const [dirs, setDirs] = useState<FileEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (current) return;
    let live = true;
    computersApi.call<string | null>(c.id, "home_dir").then((h) => { if (live) setPath((p) => p || h || "/"); }, (e) => { if (live) setError(callError(e)); });
    return () => { live = false; };
  }, [c.id, current]);

  // the folders under `path` (after the typing stops)
  useEffect(() => {
    if (!path) return;
    let live = true;
    const t = setTimeout(() => {
      computersApi.call<FileEntry[]>(c.id, "fs_list", { dir: path, showIgnored: false })
        .then((l) => { if (live) { setDirs(l.filter((e) => e.isDir)); setError(null); } })
        .catch((e) => { if (live) { setDirs(null); setError(callError(e)); } });
    }, 200);
    return () => { live = false; clearTimeout(t); };
  }, [c.id, path]);

  const up = useMemo(() => parentOf(path), [path]);
  const pick = () => {
    if (!path.trim() || error) return;
    useRemoteWorkspaces.getState().setCwd(c.id, path.trim());
    close();
  };

  return (
    <Dialog open onClose={close} dirty={false} width={560} title={<span className="flex items-center gap-2"><FolderOpen className="size-4" />Open a folder on {c.name}</span>}
      footer={<><Button variant="ghost" onClick={close}>Cancel</Button><Button variant="primary" disabled={!path.trim() || !!error} onClick={pick}>Open folder</Button></>}>
      <div className="space-y-3 text-[13px]">
        <Field label={`Folder on ${c.name}`}>
          <div className="flex gap-1.5">
            <Button size="sm" className="h-7" disabled={!up} title="Up one folder" onClick={() => up && setPath(up)}><ArrowUp className="size-3.5" /></Button>
            <Input autoFocus className="flex-1 font-mono" value={path} onChange={(e) => setPath(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter") pick(); }} />
          </div>
        </Field>
        <div className="h-64 overflow-y-auto rounded-md border border-line bg-app">
          {!dirs && !error && <div className="flex items-center gap-2 p-3 text-muted"><Spinner className="size-3.5" />Asking {c.name}…</div>}
          {error && <div className="p-3 text-[12px] text-danger">{error}</div>}
          {dirs?.length === 0 && !error && <div className="p-3 text-[12px] text-faint">No folders in here.</div>}
          {!error && dirs?.map((d) => (
            <button key={d.path} className="flex w-full items-center gap-2 px-3 py-1 text-left hover:bg-hover" onClick={() => setPath(d.path)}>
              <Folder className="size-3.5 shrink-0 text-muted" /><span className="truncate">{d.name}</span>
            </button>
          ))}
        </div>
      </div>
    </Dialog>
  );
}
