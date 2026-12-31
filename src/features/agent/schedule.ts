// Scheduled DevCat Agent jobs in the window (src-tauri/src/agent_jobs.rs): a version that moves
// when the backend says they changed (lists reload on it), a toast when one finishes or needs the
// user, and how a schedule reads. The app shell imports this once, so the toasts show anywhere.
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { create } from "zustand";
import { api } from "../../lib/api";
import { openClaudeWorkspace } from "../claude/open";

export const useJobs = create<{ version: number }>(() => ({ version: 0 }));

type JobEvent = { type: "changed" | "finished" | "waiting"; jobId?: string; name?: string; sessionId?: string | null; end?: string; message?: string };

void listen<JobEvent>("agent-jobs", (e) => {
  useJobs.setState((s) => ({ version: s.version + 1 }));
  const p = e.payload;
  if (p.type === "changed" || !p.jobId) return;
  const action = p.sessionId ? { label: "Open", onClick: () => void openRun(p.jobId!, p.sessionId!) } : undefined;
  if (p.type === "waiting") toast.warning(`${p.name}: needs you`, { description: p.message, action, duration: 20_000 });
  else if (p.end === "answered") toast.success(`${p.name} finished`, { description: p.message, action });
  else toast.error(`${p.name} didn't finish`, { description: p.message, action });
}).catch(() => {});

/** Open a run's chat in a tab of the job's folder. */
export async function openRun(jobId: string, sessionId: string) {
  const job = (await api.agentJobs(null)).find((j) => j.id === jobId);
  if (!job) return;
  // the tab takes the chat's title ("Morning report · Oct 23, 09:00")
  const title = (await api.agentSessions(job.cwd).catch(() => [])).find((s) => s.id === sessionId)?.title ?? job.name;
  openClaudeWorkspace(job.cwd, { providerId: job.providerId, sessionId, title });
}

export { scheduleText, whenNext } from "./scheduleText";
