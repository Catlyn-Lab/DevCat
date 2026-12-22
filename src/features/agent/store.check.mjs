// The chat store's questions before a chat ends (`pnpm check:agent`): it's loaded as Vite loads it,
// with the confirm dialog and the backend made up here.
import assert from "node:assert/strict";
import { createServer } from "vite";

const calls = [], asked = [];
let answer = false;
globalThis.window = { addEventListener: () => {}, removeEventListener: () => {}, __TAURI_INTERNALS__: { metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } }, transformCallback: () => 0, invoke: async (cmd) => (calls.push(cmd), cmd === "agent_fork" ? "new" : undefined) } };
globalThis.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
globalThis.location = new URL("http://localhost/");
globalThis.ask = async (opts) => (asked.push(opts.title), answer);

const server = await createServer({
  configFile: false, logLevel: "error", server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true },
  plugins: [{ name: "no-dialogs", enforce: "pre", resolveId: (id) => (id.endsWith("connections/dialogs") ? "\0dialogs" : null), load: (id) => (id === "\0dialogs" ? "export const confirmDialog = (o) => globalThis.ask(o);" : null) }],
});
try {
  const { editMessage, useAgent } = await server.ssrLoadModule("/src/features/agent/store.ts");
  const chat = () => ({ sessionId: "old", busy: false, items: [{ kind: "user", key: "u", text: "hi", attachments: [] }], shells: [{ id: "job_1", state: "running" }] });
  useAgent.setState({ chats: { tab: chat() } });
  await editMessage("tab", "u");
  assert.deepEqual([asked, calls], [["Edit this message?"], []], "editing an earlier message asks before the background commands stop");
  answer = true;
  await editMessage("tab", "u");
  assert.deepEqual(calls, ["agent_fork", "agent_close"]);
  console.log("agent store: ok");
} finally {
  await server.close();
}
