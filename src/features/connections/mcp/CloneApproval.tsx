// The question before a clone of a project's git remote counts as the project's folder
// (src-tauri/src/project_clones.rs): what a folder says it's a clone of comes from the folder itself,
// so agents there get the project's connections only once the user allowed that folder.
// Mounted once, in AppShell; the answers are listed in ProjectAgentsDialog.
import { listen } from "@tauri-apps/api/event";
import { GitBranch } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { Button, Dialog } from "../../../components/ui";
import { api, errMsg } from "../../../lib/api";
import type { ProjectClone, ProjectClones } from "../../../lib/types";
import { useConnections } from "../../../store/connections";
import { FRESH_MS, leftOver, settled } from "../../agent/keys";

export const useClones = create<ProjectClones>(() => ({ waiting: [], allowed: [], refused: [] }));

export const loadClones = () => api.projectClones().then((c) => useClones.setState(c)).catch(() => {});

export async function answerClone(clone: ProjectClone, allow: boolean) {
  try {
    await api.projectCloneAnswer(clone, allow);
  } catch (e) {
    toast.error(errMsg(e));
  }
  await loadClones();
}

const idOf = (c: ProjectClone) => JSON.stringify([c.path, c.remote, c.project]);

export function CloneApprovalPrompt() {
  const waiting = useClones((s) => s.waiting);
  const projects = useConnections((s) => s.projects);
  // closed without an answer: asked again when DevCat starts next (and listed at the project)
  const [later, setLater] = useState<string[]>([]);
  useEffect(() => {
    void loadClones();
    const off = listen("project-clones", () => void loadClones());
    // one found by `devcat mcp` itself, another process, brings no event
    const onFocus = () => void loadClones();
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("focus", onFocus);
      void off.then((f) => f()).catch(() => {});
    };
  }, []);
  const clone = waiting.find((c) => !later.includes(idOf(c)) && projects.some((p) => p.id === c.project));
  if (!clone) return null;
  const id = idOf(clone);
  return <Prompt key={id} clone={clone} project={projects.find((p) => p.id === clone.project)?.name ?? ""} onLater={() => setLater((l) => [...l, id])} />;
}

function Prompt({ clone, project, onLater }: { clone: ProjectClone; project: string; onLater: () => void }) {
  const [busy, setBusy] = useState(false);
  // what was typed or clicked for something else as this came up answers nothing
  const [since] = useState(() => performance.now());
  const [ready, setReady] = useState(false);
  useEffect(() => {
    const t = window.setTimeout(() => setReady(true), FRESH_MS);
    return () => clearTimeout(t);
  }, []);
  const guard = (e: React.KeyboardEvent) => { if (leftOver(e.nativeEvent, since, performance.now())) e.preventDefault(); };
  const answer = (allow: boolean) => {
    if (!settled(since, performance.now())) return;
    setBusy(true);
    void answerClone(clone, allow).finally(() => setBusy(false));
  };
  return (
    <Dialog
      open
      onClose={() => { if (settled(since, performance.now())) onLater(); }}
      title={<span className="inline-flex items-center gap-2"><GitBranch className="size-4" />Is this folder part of {project}?</span>}
      width={600}
      footer={
        <>
          <Button autoFocus onKeyDown={guard} onClick={() => answer(false)} disabled={busy}>Don't allow</Button>
          <Button variant="primary" onKeyDown={guard} onClick={() => answer(true)} disabled={busy || !ready}>Allow this folder</Button>
        </>
      }
    >
      <div className="space-y-2.5 text-[13px]">
        <p>An agent works in this folder, which says it's a clone of <span className="font-mono">{clone.remote}</span>, a git remote of <b>{project}</b>:</p>
        <pre className="selectable max-h-[30vh] overflow-auto rounded-md border border-line bg-raised p-2 font-mono text-[12px] whitespace-pre-wrap break-all">{clone.path}</pre>
        <p>If you allow it, agents there use {project}'s connections. Allow it only if you cloned it yourself: a downloaded folder can claim any remote.</p>
        <p className="text-[12px] text-muted">DevCat asks once per folder. You can change the answer at the project → Code folders &amp; MCP.</p>
      </div>
    </Dialog>
  );
}
