// An agent on a computer wants to change data on a connection set to ask first (the computer's
// src-tauri/src/mcp_gate.rs): what would run, with Run it / Don't allow. Only phones paired with full
// access get these. Mounted once, over every screen. And another computer that asks one of them to
// pair (Computers → Add a computer there): both show the same number.
import { useEffect, useRef, useState } from "react";
import { errMsg } from "./lib/rpc";
import { answerAsk, answerPairAsk, hideAsk, hidePairAsk, holdBack, toast, useApp, type McpAsk, type PairAsk } from "./lib/store";
import { Btn, Note } from "./ui";

/** A tap meant for the screen below answers nothing. */
const FRESH_MS = 600;

export function McpAskCard() {
  const asks = useApp((s) => s.asks);
  const ask = asks[0];
  const pair = useApp((s) => s.pairAsks[0]);
  return ask ? <Card key={ask.id} ask={ask} more={asks.length - 1} /> : pair ? <PairCard key={pair.requestId} ask={pair} /> : null;
}

function PairCard({ ask }: { ask: PairAsk }) {
  const machine = useApp((s) => s.machines.find((m) => m.id === ask.machine)?.name) ?? "your computer";
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const t = setTimeout(() => setReady(true), FRESH_MS);
    const release = holdBack(() => hidePairAsk(ask.requestId));
    return () => { clearTimeout(t); release(); };
  }, [ask.requestId]);
  const answer = async (ok: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await answerPairAsk(ask, ok ? "full" : null);
      if (ok) toast(`${ask.name} is paired with ${machine}`, "ok");
    } catch (e) {
      setError(errMsg(e));
      setBusy(false);
    }
  };
  return (
    <div className="fixed inset-0 z-[55] flex flex-col justify-end bg-black/60" role="dialog" aria-label="Pair this computer?">
      <div className="flex max-h-[88%] flex-col gap-3 overflow-y-auto rounded-t-2xl border-t border-line bg-panel px-4 pt-4" style={{ paddingBottom: "max(20px, env(safe-area-inset-bottom))" }}>
        <div className="text-[16px] font-semibold">Pair {ask.name} with {machine}?</div>
        <div className="rounded-xl border border-accent/50 bg-accent/5 p-3 text-center"><div className="text-[12.5px] text-muted">{ask.name} must show the same number:</div><div className="mt-1 font-mono text-[28px] font-semibold tracking-widest">{ask.number}</div></div>
        <div className="text-[12.5px] text-muted">It asks from your own Tailscale network. With this it can start programs on {machine} and type into its terminals. Another number, or you didn't ask for this? Don't allow it.</div>
        {error && <div className="text-[12.5px] break-words text-danger">{error}</div>}
        <div className="flex gap-2">
          <Btn className="flex-1" disabled={busy || !ready} onClick={() => void answer(false)}>Don't allow</Btn>
          <Btn className="flex-1" variant="primary" disabled={busy || !ready} onClick={() => void answer(true)}>Allow</Btn>
        </div>
      </div>
    </div>
  );
}

function Card({ ask, more }: { ask: McpAsk; more: number }) {
  const machine = useApp((s) => s.machines.find((m) => m.id === ask.machine)?.name);
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const close = useRef(() => hideAsk(ask.id));
  useEffect(() => {
    const t = setTimeout(() => setReady(true), FRESH_MS);
    const release = holdBack(() => close.current());
    return () => { clearTimeout(t); release(); };
  }, []);
  const answer = async (ok: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await answerAsk(ask, ok);
    } catch (e) {
      setError(errMsg(e));
      setBusy(false);
    }
  };
  return (
    <div className="fixed inset-0 z-[55] flex flex-col justify-end bg-black/60" role="dialog" aria-label="Let an agent change data?">
      <div className="flex max-h-[88%] flex-col gap-2.5 rounded-t-2xl border-t border-line bg-panel px-4 pt-4" style={{ paddingBottom: "max(20px, env(safe-area-inset-bottom))" }}>
        <div className="text-[16px] font-semibold">Let an agent change data?</div>
        <div className="text-[13px] break-words"><b>{ask.agent}</b> asks to run <span className="font-mono">{ask.tool}</span> on <b>{ask.connection}</b>{machine && <> ({machine})</>}.</div>
        <pre className="selectable min-h-0 flex-1 overflow-auto rounded-xl border border-line bg-raised p-2.5 font-mono text-[12px] break-all whitespace-pre-wrap">{ask.statement}{ask.tooLong && "\n…"}</pre>
        {ask.tooLong && <Note>This is only the start: the change is too long to check here. Allow it in DevCat on the computer.</Note>}
        {error && <div className="text-[12.5px] break-words text-danger">{error}</div>}
        <div className="text-[11.5px] text-muted">Nothing runs without your answer; DevCat stops waiting after 45 seconds.{more > 0 && ` ${more} more waiting.`}</div>
        <div className="flex gap-2">
          <Btn className="flex-1" disabled={busy || !ready} onClick={() => void answer(false)}>Don't allow</Btn>
          <Btn className="flex-1" variant="primary" disabled={busy || !ready || ask.tooLong} onClick={() => void answer(true)}>Run it</Btn>
        </div>
      </div>
    </div>
  );
}
