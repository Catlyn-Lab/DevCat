// Closing a tab that shows a terminal of another computer: end it there, or ask (closing.ts decides).
import { useEffect, useRef } from "react";
import { toast } from "sonner";
import { setCloseGuard } from "../../store/tabs";
import { useUi } from "../../store/ui";
import { choiceDialog, confirmDialog } from "../connections/dialogs";
import { endOnClose } from "../terminal/ptyBackend";
import { computersApi } from "./api";
import { closePlan } from "./closing";
import type { AgentsAnswer } from "./running";
import { shownState, useComputers } from "./store";

/** How long the computer gets to say who else uses the terminal, before the question comes anyway. */
const ASK_MS = 4000;

export interface RemoteTab {
  id: string;
  title: string;
  computer?: string;
  computerName?: string;
  /** The terminal there; null: none yet (`starting`), or it ended. */
  pty: string | null;
  starting: boolean;
  /** This computer started it. */
  own: boolean;
  working: boolean;
}

/** Guards the close of a remote tab (✕, middle click, ⌘W, Close others). A tab closed with `force`
 *  (Detach, Move to new window) doesn't come here, and leaves the program running. */
export function useRemoteClose(tab: RemoteTab) {
  const latest = useRef(tab);
  latest.current = tab;
  const asking = useRef<Promise<boolean> | null>(null);
  useEffect(() => {
    if (!tab.computer) return;
    // ✕ pressed twice asks once
    return setCloseGuard(tab.id, () => (asking.current ??= mayClose(latest.current).finally(() => { asking.current = null; })));
  }, [tab.id, tab.computer]);
}

/** Whether the tab may close (it asks when it must); marks the program to end when the user wants that. */
export async function mayClose(t: RemoteTab): Promise<boolean> {
  const computer = t.computer!;
  const { computers, conn } = useComputers.getState();
  const c = computers.find((x) => x.id === computer);
  const name = t.computerName ?? c?.name ?? "the other computer";
  const online = !!c && shownState(c, conn[computer]) === "online";
  const readonly = c?.access === "readonly";
  const said = t.pty && online && !readonly
    ? await Promise.race([
      computersApi.call<AgentsAnswer>(computer, "agents").catch(() => null),
      new Promise<null>((r) => setTimeout(() => r(null), ASK_MS)),
    ])
    : null;
  const plan = closePlan({
    name, online, readonly, starting: t.starting, running: !!t.pty, own: t.own, working: t.working,
    there: said?.terminals ? said.terminals.find((x) => x.id === t.pty) ?? "gone" : null,
    agent: said?.agents?.find((a) => a.ptyId === t.pty)?.status,
  });
  const end = () => {
    endOnClose(t.id, (e) => toast.error(`Couldn't end "${t.title}" on ${name}: ${e}`, {
      description: `It may still run there: Computers → ${name} → Running.`,
      action: { label: "Computers", onClick: () => useUi.getState().setSidebar("computers") },
      duration: 15_000,
    }));
    return true;
  };
  if (plan.do === "close") return true;
  if (plan.do === "end") return end();
  if (plan.do === "offline") {
    return confirmDialog({
      title: `${name} isn't connected`,
      message: `The program can't be ended there now. If you close the tab, it keeps running on ${name}: you find it under Computers → ${name} → Running when the computer is back.`,
      confirmLabel: "Close tab",
    });
  }
  const pick = await choiceDialog({
    title: `End it on ${name}?`,
    message: `${plan.why.join(" ")} "Keep running" closes only this tab.`,
    confirmLabel: `End on ${name}`,
    otherLabel: "Keep running",
    danger: true,
    width: 460,
  });
  if (pick === "confirm") return end();
  return pick === "other";
}
