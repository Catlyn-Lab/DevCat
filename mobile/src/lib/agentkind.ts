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
