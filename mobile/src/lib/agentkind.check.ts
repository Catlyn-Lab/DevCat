// `pnpm mobile:check-kind`
import { agentKind, agentName, canChat, isAgentTerminal } from "./agentkind.ts";

function eq(got: unknown, want: unknown, what: string) {
  if (JSON.stringify(got) !== JSON.stringify(want)) throw new Error(`${what}: ${JSON.stringify(got)} != ${JSON.stringify(want)}`);
}

const t = (program: string, agent = false, kind?: string) => ({ program, agent, agentKind: kind });

eq(agentKind(t("claude", true)), "claude", "Claude Code");
eq(agentKind(t("agy", false, "antigravity")), "antigravity", "the computer says");
eq(agentKind(t("agent", false, "cursor")), "cursor", "whatever its command is called");
eq(agentKind(t("agy")), "antigravity", "an older computer: by the program");
eq(agentKind(t("C:\\Tools\\Codex.CMD")), "codex", "a Windows path");
eq(agentKind(t("/usr/local/bin/opencode")), "opencode", "a path");

// Home lists agents, never plain shells
eq(
  [t("claude", true), t("agy", false, "antigravity"), t("codex"), t("zsh"), t("bash"), t("powershell.exe"), t("node"), t("toString"), t("constructor"), t("shell")].filter(isAgentTerminal).map((x) => x.program),
  ["claude", "agy", "codex"],
  "Home",
);

eq(agentName("antigravity"), "Antigravity", "its name");
eq(agentName("claude"), "Claude Code", "Claude Code's");
eq(agentName("custom"), "The agent", "a connection's own command");

const reads = ["antigravity"];
eq(canChat(t("claude", true), []), true, "Claude Code, on any computer");
eq(canChat(t("agy", false, "antigravity"), reads), true, "a kind the computer reads");
eq(canChat(t("codex", false, "codex"), reads), false, "one it doesn't");
eq(canChat(t("agy"), reads), false, "no kind from the computer");
eq(canChat(t("agy", false, "antigravity"), []), false, "an older computer");
eq(canChat(t("zsh"), reads), false, "a shell");
eq(canChat({ ...t("agy", false, "antigravity"), cwd: "ssh://devbox/srv/app" }, reads), false, "on an SSH host");
eq(canChat(undefined, reads), false, "no terminal yet");

console.log("agentkind: ok");
