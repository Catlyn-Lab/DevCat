// Open a terminal of another computer in a tab: a new shell or agent, a past session, or a
// terminal that already runs there. One way for the sidebar, notifications and copies of a tab.
import type { AiProvider, AiSession } from "../../lib/types";
import { openTab } from "../../store/tabs";
import type { TabSpec } from "../../tabs/types";
import { KINDS } from "../claude/providers";
import { findRemoteTab } from "../terminal/ptyBackend";
import type { Computer } from "./api";
import { baseName, launchArgs, profileProgram, programBase, programLabel, remoteTabKey, remoteTitle, type RunningTerminal } from "./running";

type TerminalSpec = Extract<TabSpec, { type: "terminal" }>;

/** A shell in `cwd` there. */
export function openShell(c: Computer, cwd: string) {
  openTab({ type: "terminal", cwd, computer: c.id, computerName: c.name }, remoteTitle("Shell", cwd, c.name));
}

/** A coding agent in `cwd` there, with one of that computer's AI connections; `session`: go on with
 *  that session of the same agent (opened twice, its tab shows). `modeArgs`: the permission choice
 *  (`launchModeArgs`). */
export function openAgent(c: Computer, cwd: string, p: AiProvider, session?: Pick<AiSession, "id" | "kind" | "title" | "resume">, modeArgs: string[] = []) {
  const args = launchArgs(modeArgs, session?.resume);
  const title = session?.title.trim();
  openTab(
    {
      type: "terminal", cwd, computer: c.id, computerName: c.name, program: profileProgram(p, KINDS), providerId: p.id, agentLabel: p.name, agentKind: p.kind,
      ...(args.length ? { args } : {}),
    },
    title ? `${baseName(cwd)} · ${title.slice(0, 28)}${title.length > 28 ? "…" : ""} · ${c.name}` : remoteTitle(p.name, cwd, c.name),
    session ? `${session.kind}@${c.id}/${session.id}` : undefined,
  );
}

/** A terminal that runs there: the tab that shows it, else a new one attached to it. */
export function openRunning(c: Computer, t: RunningTerminal) {
  const label = programLabel(t.program, KINDS);
  openTab(
    { type: "terminal", cwd: t.cwd, computer: c.id, computerName: c.name, program: t.program, attach: t.id, agentLabel: label, mine: t.mine, origin: t.origin },
    remoteTitle(label, t.cwd, c.name),
    findRemoteTab(c.id, t.id) ?? remoteTabKey(c.id, t.id),
  );
}

/** Duplicate / split / copy of a tab on another computer: the same kind of terminal, started anew in the
 *  same folder. Not the same terminal twice, and never a second agent on one session. */
export function freshRemote(spec: TerminalSpec): TerminalSpec {
  const { attach, args: _a, mine: _m, origin: _o, ...rest } = spec;
  if (!attach || !rest.program) return rest;
  // an attached tab knows only the program's name: an agent starts again, a shell is the login shell
  const known = Object.values(KINDS).some((k) => k.program && k.program === programBase(rest.program!));
  if (known) return rest;
  const { program: _p, agentLabel: _l, ...shell } = rest;
  return shell;
}
