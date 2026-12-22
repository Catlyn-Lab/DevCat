// A page that was loaded again, or a window that took over from one that crashed or did not answer
// (src-tauri/src/page_crash.rs), starts empty while the terminals still run: they get their tabs back.
import { toast } from "sonner";
import { api } from "../../lib/api";
import { useTabs } from "../../store/tabs";
import { basename } from "../files/format";

let asked = false;

/** Once per page. A window that just opened has nothing to bring back. */
export function recoverPage() {
  if (asked) return;
  asked = true;
  void api.pageRecover().then(({ lost, terminals }) => {
    for (const t of terminals) {
      useTabs.getState().openBackground(
        // (only an agent's program: any other is a name to show, and a copy of the tab is a shell)
        { type: "terminal", cwd: t.cwd, program: t.agent ? "claude" : undefined, attach: t.id, own: true },
        `${t.agent ? "claude" : "Terminal"} · ${basename(t.cwd)}`,
        `own-pty:${t.id}`,
      );
    }
    const n = terminals.length;
    const back = n ? `${n === 1 ? "Its terminal is" : `Its ${n} terminals are`} still running and back in ${n === 1 ? "a tab" : "tabs"}.` : "";
    if (lost === "frozen") toast.info("The window you closed did not answer", { description: `${back} Its other tabs, and edits that were not saved, are gone.`.trim(), duration: Infinity });
    else if (lost === "crashed") toast.warning("This window's page crashed and was loaded again", { description: `${back} Other tabs, and edits that were not saved, are gone.`.trim(), duration: Infinity });
    else if (n) toast.info("This window's page was loaded again", { description: back });
  }).catch(() => {});
}
