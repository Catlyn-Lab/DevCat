// DevCat loads this into the opencode it starts in a terminal (OPENCODE_TUI_CONFIG, see
// opencode_chat.rs). It writes which session is on screen and what it does to the file named by
// DEVCAT_OPENCODE_STATE, for the status and the chat on the phone. No network, no settings.
import { readFileSync, renameSync, writeFileSync } from "node:fs";

const alive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e.code === "EPERM";
  }
};

export default {
  id: "devcat-status",
  tui: async (api) => {
    const file = process.env.DEVCAT_OPENCODE_STATE;
    if (!file) return;
    // another opencode owns it (one started from inside this terminal's)
    try {
      const { pid } = JSON.parse(readFileSync(file, "utf8"));
      if (pid !== process.pid && alive(pid)) return;
    } catch {}
    // sessions something was asked in: a helper's question shows in its parent
    const asking = new Set();
    let stopped = false;
    let last = "";
    const pending = (id) => {
      const helpers = [...asking].filter((s) => api.state.session.get(s)?.parentID === id);
      for (const s of [id, ...helpers]) {
        const p = api.state.session.permission(s)[0];
        if (p) return { kind: "permission", text: `Approve ${p.permission}: ${(p.patterns ?? []).join(" ")}` };
        if (api.state.session.question(s).length) return { kind: "question" };
      }
      return null;
    };
    const write = () => {
      try {
        const route = api.route.current;
        const id = route?.name === "session" ? String(route.params?.sessionID ?? "") : "";
        const type = id ? api.state.session.status(id)?.type : undefined;
        const busy = !!type && type !== "idle";
        if (busy) stopped = false;
        const directory = id ? (api.state.session.get(id)?.directory ?? null) : null;
        const state = JSON.stringify({ pid: process.pid, session: id || null, directory, busy, stopped, ask: id ? pending(id) : null });
        if (state === last) return;
        writeFileSync(`${file}.tmp`, state, { mode: 0o600 });
        renameSync(`${file}.tmp`, file);
        last = state;
      } catch {}
    };
    // the user stopped the turn: that isn't a finished one
    api.event.on("session.error", (e) => {
      if (e.properties.error?.name === "MessageAbortedError") stopped = true;
    });
    for (const asked of ["permission.asked", "question.asked"]) api.event.on(asked, (e) => asking.add(e.properties.sessionID));
    const timer = setInterval(write, 250);
    api.lifecycle.onDispose(() => clearInterval(timer));
    write();
  },
};
