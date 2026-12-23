// "Pause AI access" (src-tauri/src/mcp_gate.rs), shared by the Settings menu, Sync MCP and the macOS
// app menu. `devcat mcp off` changes it from another process, so it's read again on focus.
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { api } from "../../../lib/api";

export const useMcpPaused = create<{ paused: boolean }>(() => ({ paused: false }));

const read = () => void api.mcpPaused().then((paused) => useMcpPaused.setState({ paused }), () => {});

let started = false;
/** Subscribe once per window. */
export function watchMcpPaused() {
  if (started) return;
  started = true;
  read();
  void listen<boolean>("mcp-paused", (e) => useMcpPaused.setState({ paused: e.payload }));
  window.addEventListener("focus", read);
}

/** Pause or resume every agent's use of DevCat, at once. */
export async function setMcpPaused(on: boolean) {
  await api.mcpSetPaused(on);
  useMcpPaused.setState({ paused: on });
}
