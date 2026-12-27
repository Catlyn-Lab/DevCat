// Which coding agent a terminal of the computer runs: what Home lists (chats.tsx), what the Terminal
// tab counts as an agent (terminals.tsx), and what the terminal screen calls it and offers (agents.tsx).
// No runtime imports: `pnpm mobile:check-kind` runs agentkind.check.ts with plain node.

export interface AgentTerminal {
  /** Claude Code. */
  agent: boolean;
  program: string;
  cwd?: string;
  /** Another agent's kind (`antigravity`, `codex`…), from DevCat after 0.43. */
  agentKind?: string | null;
}

/** Program → kind, for a computer that doesn't send the kind yet (its list: `notify::AGENT_CLIS`). */
const PROGRAMS: Record<string, string> = {
  codex: "codex", gemini: "gemini", agy: "antigravity", antigravity: "antigravity", "cursor-agent": "cursor", opencode: "opencode",
  aider: "aider", goose: "goose", amp: "amp", qwen: "qwen", copilot: "copilot", crush: "crush", commandcode: "commandcode", hermes: "hermes",
};
const NAMES: Record<string, string> = {
  claude: "Claude Code", codex: "Codex", gemini: "Gemini CLI", antigravity: "Antigravity", cursor: "Cursor", opencode: "opencode",
  aider: "Aider", goose: "goose", amp: "Amp", qwen: "Qwen Code", copilot: "GitHub Copilot", crush: "Crush", commandcode: "Command Code", hermes: "Hermes Agent",
};

/** null: a plain terminal. */
export function agentKind(t: AgentTerminal | null | undefined): string | null {
  if (!t) return null;
  if (t.agent) return "claude";
  if (t.agentKind) return t.agentKind;
  const base = (t.program.split(/[\\/]/).pop() ?? "").toLowerCase().replace(/\.(exe|cmd|bat)$/, "");
  return Object.prototype.hasOwnProperty.call(PROGRAMS, base) ? PROGRAMS[base] : null;
}

export const isAgentTerminal = (t: AgentTerminal) => agentKind(t) !== null;

export const agentName = (kind: string | null) => (kind && NAMES[kind]) || "The agent";

/** Whether the terminal can show as a chat: Claude Code's can; another agent's when the computer
 *  says it reads that kind (`transcripts` of its `agents` answer), and it runs on the computer: an
 *  SSH host's logs aren't read. */
export const canChat = (t: AgentTerminal | null | undefined, readable: string[]) => !!t && (t.agent || (!!t.agentKind && readable.includes(t.agentKind) && !t.cwd?.startsWith("ssh://")));

/** The session a terminal's chat shows, and whether the computer told a status of the terminal. */
export interface ChatSession { session: string | null; status: boolean }

/** What a terminal's chat shows next. `told`: the session the computer says now; `gone`: the terminal
 *  ended. A terminal that ends loses its status first, and then says no session, or an older one: the
 *  chat stays on the one it showed (a computer reads another agent's chat only while its terminal is
 *  open, so it couldn't be read again). */
export function chatSession(last: ChatSession, told: string | null, status: boolean, gone: boolean): ChatSession {
  return (gone || (last.status && !status)) && last.session ? last : { session: told, status };
}

/** How long after the first Esc the second one goes: a press of its own, since a program that gets
 *  both bytes in one read takes them for another key. */
export const SECOND_ESC_MS = 200;

/** "Stop the answer": Esc. opencode (1.18.26) stops only at a second one within 5 seconds (Claude
 *  Code, Codex and Antigravity at the first). Not sent once the turn ended: at opencode's message box
 *  two Esc do nothing, but there's no reason for it. */
export async function stopAnswer(kind: string | null, esc: () => Promise<unknown>, works: () => boolean, wait = (ms: number) => new Promise((r) => setTimeout(r, ms))): Promise<void> {
  await esc();
  if (kind !== "opencode") return;
  await wait(SECOND_ESC_MS);
  if (works()) await esc();
}

/** What's written into a terminal for an image sent to the computer, and whether its program takes it
 *  as an image (else only the file's path is there). Claude Code, `agy` 1.6.4, Codex 0.179.0 and
 *  opencode 1.18.26 take a pasted path as the image; the last three need one with a space in quotes
 *  (`agy` and Codex, checked). An agent on an SSH host has no such file. */
export function imageInput(kind: string | null, path: string, cwd = ""): { data: string; image: boolean } {
  const quoted = /\s/.test(path) ? `"${path}"` : path;
  // (a paste, bracketed, like dropping the file on the terminal)
  const pasted = (p: string) => `\x1b[200~${p}\x1b[201~`;
  if (kind === "claude") return { data: pasted(path), image: true };
  if ((kind === "antigravity" || kind === "codex" || kind === "opencode") && !cwd.startsWith("ssh://")) return { data: pasted(quoted), image: true };
  return { data: `${quoted} `, image: false };
}
