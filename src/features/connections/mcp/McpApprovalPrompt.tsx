// The question before an agent changes data on a connection set to ask (Edit connection →
// Advanced; src-tauri/src/mcp_gate.rs): which agent, which connection and exactly what would run.
// Mounted once, in AppShell.
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { ShieldQuestion } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { Button, Dialog } from "../../../components/ui";
import { api, errMsg } from "../../../lib/api";
import type { McpApproval } from "../../../lib/types";
import { IS_MAIN_WINDOW } from "../../../lib/windows";
import { FRESH_MS, leftOver, settled } from "../../agent/keys";
import { agentName } from "./agents";

const useAsks = create<{ asks: McpApproval[] }>(() => ({ asks: [] }));
const without = (id: string) => useAsks.setState((s) => ({ asks: s.asks.filter((a) => a.id !== id) }));

export function McpApprovalPrompt() {
  const asks = useAsks((s) => s.asks);
  const ask = asks[0];
  useEffect(() => {
    const add = (a: McpApproval) => useAsks.setState((s) => ({ asks: [...s.asks.filter((x) => x.id !== a.id), a] }));
    const offs = [
      listen<McpApproval>("mcp-approval", (e) => {
        add(e.payload);
        if (IS_MAIN_WINDOW && !document.hasFocus()) void getCurrentWindow().requestUserAttention(UserAttentionType.Critical).catch(() => {});
      }),
      listen<{ id: string }>("mcp-approval-resolved", (e) => without(e.payload.id)),
    ];
    // (a window that opens later)
    void Promise.all(offs).then(() => api.mcpApprovalPending()).then((l) => l.forEach(add)).catch(() => {});
    return () => offs.forEach((off) => void off.then((f) => f()).catch(() => {}));
  }, []);
  return ask ? <Prompt key={ask.id} ask={ask} more={asks.length - 1} /> : null;
}

function Prompt({ ask, more }: { ask: McpApproval; more: number }) {
  const [busy, setBusy] = useState(false);
  // what was typed or clicked for something else as this came up answers nothing
  const [since] = useState(() => performance.now());
  const [ready, setReady] = useState(false);
  useEffect(() => {
    const t = window.setTimeout(() => setReady(true), FRESH_MS);
    return () => clearTimeout(t);
  }, []);
  const guard = (e: React.KeyboardEvent) => { if (leftOver(e.nativeEvent, since, performance.now())) e.preventDefault(); };
  const answer = async (ok: boolean) => {
    setBusy(true);
    try {
      await api.mcpApprovalAnswer(ask.id, ok);
    } catch (e) {
      if (ok) toast.error(errMsg(e));
    } finally {
      without(ask.id);
    }
  };
  return (
    <Dialog
      open
      onClose={() => { if (settled(since, performance.now())) void answer(false); }}
      title={<span className="inline-flex items-center gap-2"><ShieldQuestion className="size-4" />Let an agent change data?</span>}
      width={600}
      footer={
        <>
          {more > 0 && <span className="mr-auto text-[12px] text-muted">{more} more waiting</span>}
          <Button autoFocus onKeyDown={guard} onClick={() => void answer(false)} disabled={busy}>Don't allow</Button>
          <Button variant="primary" onKeyDown={guard} onClick={() => { if (settled(since, performance.now())) void answer(true); }} disabled={busy || !ready}>Run it</Button>
        </>
      }
    >
      <div className="space-y-2.5 text-[13px]">
        <p><b>{agentName(ask.agent)}</b> asks to run <span className="font-mono">{ask.tool}</span> on <b>{ask.connection}</b>.</p>
        <pre className="selectable max-h-[45vh] overflow-auto rounded-md border border-line bg-raised p-2 font-mono text-[12px] whitespace-pre-wrap break-all">{ask.statement}</pre>
        <p className="text-[12px] text-muted">Nothing runs without your answer; DevCat stops waiting after 45 seconds.</p>
      </div>
    </Dialog>
  );
}
