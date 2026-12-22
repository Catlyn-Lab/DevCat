// What closing a tab that shows a terminal of another computer does (docs/remote-computers.md, "Closing
// a tab"). Tauri-free: `node --experimental-strip-types --test scripts/remote-closing.test.mjs`.
// Only a tab the user closes ends a program there. Everything else that takes a tab off the screen
// (Detach, Move to new window, a closed window, quitting, a crash, a lost connection) leaves it running.
import { startedBy, type RunningTerminal } from "./running.ts";

export interface CloseState {
  /** The computer's name. */
  name: string;
  /** Something runs in the tab, as far as it knows (false: it ended, or this computer was unpaired). */
  running: boolean;
  /** The tab asked for the terminal and has no answer yet. */
  starting: boolean;
  online: boolean;
  readonly: boolean;
  /** The tab's terminal is busy (its title or output says so). */
  working: boolean;
  /** This tab started the program (it isn't one the tab only attached to). */
  own: boolean;
  /** What the computer says about the terminal now; null: it couldn't be asked; "gone": it ended. */
  there: RunningTerminal | "gone" | null;
  /** Claude Code's state there (`AgentStatus.status`), if it reports one. */
  agent?: "working" | "idle" | "waiting" | null;
}

export type ClosePlan =
  /** Close the tab; nothing to end (or nothing this computer may end). */
  | { do: "close" }
  /** Close the tab and end the program. */
  | { do: "end" }
  /** Offline: it can't be ended now. */
  | { do: "offline" }
  /** Ask: "End on …", "Keep running" or cancel. `why`: one sentence per reason. */
  | { do: "ask"; why: string[] };

export function closePlan(s: CloseState): ClosePlan {
  if (s.starting) return { do: s.readonly ? "close" : "end" };
  if (!s.running || s.there === "gone") return { do: "close" };
  // a read-only pairing only watches: it can't end anything
  if (s.readonly) return { do: "close" };
  if (!s.online) return { do: "offline" };
  const t = s.there;
  const why: string[] = [];
  if (s.agent === "waiting") why.push("Its agent waits for your answer.");
  else if (s.working || s.agent === "working") why.push("It is working.");
  const mine = t?.mine ?? s.own;
  if (!mine) {
    if (!t) why.push(`This tab didn't start it, and ${s.name} didn't say who did.`);
    // an older DevCat there names the device but can't say it's this one
    else if (t.mine === undefined && t.origin !== "desktop") why.push(`It was started by ${startedBy(t.origin, s.name)}, not by this tab.`);
    else why.push(`It was started ${t.origin === "desktop" ? "in" : "by"} ${startedBy(t.origin, s.name)}.`);
  } else if (!t) why.push(`${s.name} didn't answer when DevCat asked who else shows it.`);
  if (t?.viewers?.length) why.push(`${t.viewers.join(", ")} ${t.viewers.length === 1 ? "shows" : "show"} it too.`);
  if ((t?.tabsHere ?? 0) > 1) why.push("Another DevCat tab here shows it too.");
  return why.length ? { do: "ask", why } : { do: "end" };
}

/** The end of the strip above the terminal: what closing the tab does. */
export function closeHint(s: { name: string; readonly: boolean; own: boolean; origin?: string }): string {
  if (s.readonly) return "read-only: closing the tab leaves it running there";
  if (s.own) return "closing the tab ends it there";
  const by = s.origin ? `started ${s.origin === "desktop" ? "in" : "by"} ${startedBy(s.origin, s.name)}: ` : "";
  return `${by}closing the tab asks before it ends there`;
}
