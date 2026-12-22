// A process of a terminal uses very much memory (src-tauri/src/memory_guard.rs): say so before the
// whole computer runs out, and offer to end it. Nothing is ended without a click.
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { api, errMsg } from "../../lib/api";
import { isFallbackWindow, WINDOW_LABEL } from "../../lib/windows";
import { basename, fmtSize } from "../files/format";

interface Warning { ptyId: string; window: string; pid: number; started: string; name: string; program: string; cwd: string; bytes: number }

void listen<Warning>("memory-guard", async ({ payload: w }) => {
  if (w.window !== WINDOW_LABEL && !(w.window === "main" && (await isFallbackWindow()))) return;
  const id = `memory-${w.pid}-${w.started}`;
  toast.warning(`${w.name} uses ${fmtSize(w.bytes)} of memory`, {
    // (a later warning about the same process replaces this one)
    id,
    duration: Infinity,
    description: `Process ${w.pid}, started from ${w.program} in ${basename(w.cwd)}. If it keeps growing, the computer can freeze.`,
    action: {
      label: "End process",
      onClick: () => void api.memoryGuardEnd(w.ptyId, w.pid, w.started).then(() => toast.success(`Ended ${w.name}`), (e) => toast.error(errMsg(e))),
    },
  });
}).catch(() => {});
