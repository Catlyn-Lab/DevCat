// A page that was loaded again, or a window that took over from one that crashed or did not answer
// (src-tauri/src/page_crash.rs), starts empty while the terminals still run: they get their tabs back. So does
// the first page of a DevCat whose last run died, when the terminal host kept them (TerminalHostDialog.tsx).
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { api, type Recovered } from "../../lib/api";
import { isFallbackWindow } from "../../lib/windows";
import { useTabs } from "../../store/tabs";
import { basename } from "../files/format";
import { showPhoneTerminal } from "../mobile/store";

let asked = false;

/** Once per page. A window that just opened has nothing to bring back. */
export function recoverPage() {
  if (asked) return;
  asked = true;
  // (the terminal host did not answer when DevCat started: its terminals come later)
  const late = async () => {
    if (!(await isFallbackWindow())) return;
    const r = await api.pageAdopted();
    if (r) show(r);
  };
  void listen("terminals-adopted", () => void late().catch(() => {}))
    .catch(() => {})
    .then(() => api.pageRecover())
    .then(show)
    .catch(() => {});
}

function show({ lost, terminals, ended }: Recovered) {
  for (const t of terminals) {
    if (t.origin !== "desktop") {
      showPhoneTerminal(t);
      continue;
    }
    useTabs.getState().openBackground(
      // (only an agent's program: any other is a name to show, and a copy of the tab is a shell)
      { type: "terminal", cwd: t.cwd, program: t.agent ? "claude" : undefined, attach: t.id, own: true },
      `${t.agent ? "claude" : "Terminal"} · ${basename(t.cwd)}`,
      `own-pty:${t.id}`,
    );
  }
  const n = terminals.length;
  const back = n ? `${n === 1 ? "Its terminal is" : `Its ${n} terminals are`} still running and back in ${n === 1 ? "a tab" : "tabs"}.` : "";
  if (lost === "died") {
    const gone = ended ? `${ended === 1 ? "A terminal was" : `${ended} terminals were`} ended: another version of DevCat had started ${ended === 1 ? "it" : "them"}.` : "";
    toast.warning("DevCat did not close normally", { description: `${back.replace(/^Its/, "The")} ${gone}`.trim(), duration: Infinity });
  } else if (lost === "frozen") toast.info("The window you closed did not answer", { description: `${back} Its other tabs, and edits that were not saved, are gone.`.trim(), duration: Infinity });
  else if (lost === "crashed") toast.warning("This window's page crashed and was loaded again", { description: `${back} Other tabs, and edits that were not saved, are gone.`.trim(), duration: Infinity });
  else if (n) toast.info("This window's page was loaded again", { description: back });
}
