// The agents Sync MCP knows, by the id their config names (`--agent`; `AGENTS` in
// src-tauri/src/mcp_sync.rs).
export const AGENTS: [id: string, name: string][] = [
  ["claude-code", "Claude Code"],
  ["codex", "Codex"],
  ["cursor", "Cursor"],
  ["gemini", "Gemini CLI"],
  ["command-code", "Command Code"],
  ["opencode", "OpenCode"],
  ["claude-desktop", "Claude Desktop"],
  ["copilot", "GitHub Copilot"],
  ["windsurf", "Windsurf"],
  ["cline", "Cline"],
  ["zed", "Zed"],
];

export const agentName = (id: string) => AGENTS.find(([a]) => a === id)?.[1] ?? id;
