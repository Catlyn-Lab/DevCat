// Settings → Terminals: keep terminals in a process of their own (src-tauri/src/claude/host), so they survive
// DevCat's own process dying. Off by default.
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { Checkbox, Dialog } from "../../components/ui";
import { api, errMsg, type TerminalHostStatus } from "../../lib/api";

const useOpen = create(() => ({ open: false }));
export const openTerminalHost = () => useOpen.setState({ open: true });

export function TerminalHostDialog() {
  const open = useOpen((s) => s.open);
  const [s, setS] = useState<TerminalHostStatus | null>(null);
  useEffect(() => {
    if (!open) return;
    setS(null);
    api.terminalHostStatus().then(setS).catch((e) => toast.error("Could not read the setting", { description: errMsg(e) }));
  }, [open]);
  const set = (on: boolean) => {
    api.terminalHostSet(on).then(setS).catch((e) => toast.error("Could not save the setting", { description: errMsg(e) }));
  };
  return (
    <Dialog open={open} onClose={() => useOpen.setState({ open: false })} title="Terminals" width={460}>
      {s && (
        <div className="grid gap-2 text-[12.5px]">
          <Checkbox label="Keep terminals running if DevCat crashes" checked={s.on} onChange={set} />
          <p className="text-muted">
            New terminals, and the agents in them, then run in a small process of their own. If DevCat crashes or is
            force-quit, they go on, and come back in tabs when you start DevCat again within 24 hours. If you quit or
            update DevCat, or close a tab, they end as always.
          </p>
          <p className="text-muted">Not for terminals on an SSH host, whose connection needs DevCat. This is new: if it causes trouble, turn it off.</p>
          {s.terminals > 0 && <p className="text-muted">{s.terminals === 1 ? "1 terminal runs" : `${s.terminals} terminals run`} there now.</p>}
          {s.on && s.problem && <p className="text-warn">The last terminal could not be started there and runs in DevCat itself: {s.problem}</p>}
        </div>
      )}
    </Dialog>
  );
}
