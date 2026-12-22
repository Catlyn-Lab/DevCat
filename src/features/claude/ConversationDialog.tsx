// A past conversation to read: for sessions that can't be resumed (or not from here), and "Show conversation".
import { Copy } from "lucide-react";
import { useEffect, useState } from "react";
import { Button, Dialog, Spinner } from "../../components/ui";
import type { AiConversation, AiSession } from "../../lib/types";
import { copyConversation } from "./conversation";
import { Markdown } from "./Markdown";
import { KINDS } from "./providers";

/** The most text shown; copying takes all of it. */
const SHOWN = 200_000;

export function ConversationDialog({ session, cwd, note, load, onResume, onClose }: {
  session: AiSession;
  /** null: it is on another computer, so its paths open nothing here. */
  cwd: string | null;
  /** Why it can't be resumed. */
  note?: string | null;
  load: () => Promise<AiConversation>;
  onResume?: () => void;
  onClose: () => void;
}) {
  const [c, setC] = useState<AiConversation | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    load().then((x) => { if (live) setC(x); }, (e) => { if (live) setError(String(e)); });
    return () => { live = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session.kind, session.id]);
  const cut = c && c.markdown.length > SHOWN;
  return (
    <Dialog open onClose={onClose} width={760} title={`${KINDS[session.kind].label}: ${session.title || session.id}`} footer={
      <>
        <Button variant="ghost" onClick={onClose}>Close</Button>
        {onResume && <Button onClick={() => { onClose(); onResume(); }}>Resume</Button>}
        <Button variant="primary" disabled={!c} onClick={() => c && void copyConversation(async () => c)}><Copy className="size-3.5" /> Copy conversation</Button>
      </>
    }>
      {note && <p className="mb-2 rounded-md border border-line bg-raised px-2.5 py-1.5 text-[12px] text-muted">{note}</p>}
      {c?.hidden && <p className="mb-2 text-[12px] text-faint">Values that look like secrets are replaced by [hidden].</p>}
      {error ? <p className="text-[13px] text-danger">{error}</p>
        : !c ? <div className="flex items-center gap-2 py-6 text-[13px] text-faint"><Spinner className="size-3.5" /> Reading the conversation…</div>
        : <div className="selectable max-h-[60vh] overflow-y-auto pr-2"><Markdown text={cut ? `…\n\n${c.markdown.slice(-SHOWN)}` : c.markdown} cwd={cwd} /></div>}
      {cut && <p className="mt-2 text-[12px] text-faint">Only the last part is shown. Copy conversation takes all of it.</p>}
    </Dialog>
  );
}
