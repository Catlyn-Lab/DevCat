// Small pieces the bots' views share: status dot and words, pictures and files of a chat.
import clsx from "clsx";
import { FileText, ImageOff } from "lucide-react";
import { useEffect, useState } from "react";
import { Dialog, Spinner } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { fmtSize, openExternally } from "../files/format";
import { openTab } from "../../store/tabs";
import { botsApi, type BotStatus, type Where } from "./api";

export { agentName, hm, plainTool, statusText } from "./logic";

const TONE: Record<BotStatus, string> = { working: "bg-accent", asks: "bg-warn", paused: "bg-faint/40", queued: "bg-info", noTokens: "bg-danger", elsewhere: "bg-faint", idle: "bg-ok" };
export function Dot({ status, className }: { status: BotStatus; className?: string }) {
  return <span className={clsx("inline-block size-2 shrink-0 rounded-full", TONE[status], className)} />;
}

const TYPES: Record<string, string> = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp", pdf: "application/pdf" };
const ext = (n: string) => n.split(".").pop()?.toLowerCase() ?? "";

// (a chat scrolls: what was read once isn't read again)
const cache = new Map<string, Promise<string>>();
function blobUrl(c: Where, bot: string, file: string): Promise<string> {
  const key = `${c ?? ""}/${bot}/${file}`;
  let p = cache.get(key);
  if (!p) {
    p = botsApi.file(c, bot, file).then(({ data }) => {
      const bytes = Uint8Array.from(atob(data), (x) => x.charCodeAt(0));
      return URL.createObjectURL(new Blob([bytes], { type: TYPES[ext(file)] ?? "application/octet-stream" }));
    });
    p.catch(() => cache.delete(key));
    cache.set(key, p);
  }
  return p;
}

function useBlob(c: Where, bot: string, file: string, on: boolean) {
  const [url, setUrl] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!on) return;
    let live = true;
    blobUrl(c, bot, file).then((u) => { if (live) setUrl(u); }, (e) => { if (live) setError(errMsg(e)); });
    return () => { live = false; };
  }, [c, bot, file, on]);
  return { url, error };
}

/** A file a bot shows: a picture right in the chat, else a card that opens it. */
export function FileCard({ computer, bot, data, text }: { computer: Where; bot: string; data: { file: string; name: string; size: number; image: boolean }; text: string }) {
  const [big, setBig] = useState(false);
  const pdf = ext(data.name) === "pdf";
  const { url, error } = useBlob(computer, bot, data.file, data.image || (big && pdf));
  const open = async () => {
    if (data.image || (computer && pdf)) return setBig(true);
    if (computer) return;
    const path = await botsApi.filePath(bot, data.file);
    openTab({ type: "file", path }, data.name, `file:${path}`);
  };
  return (
    <div className="flex max-w-full flex-col gap-1">
      {text && <div className="selectable whitespace-pre-wrap">{text}</div>}
      {data.image ? (
        <button onClick={() => void open()} title={`${data.name} (click to make it larger)`} className="flex w-fit max-w-full overflow-hidden rounded-lg border border-line bg-raised">
          {url ? <img src={url} alt={text || data.name} className="max-h-80 max-w-full object-contain" /> : (
            <span className="flex h-32 w-56 items-center justify-center text-faint">{error ? <ImageOff className="size-5" /> : <Spinner />}</span>
          )}
        </button>
      ) : (
        <button onClick={() => void open()} disabled={!!computer && !pdf} title={computer && !pdf ? "Open it on the computer the bot runs on" : undefined} className="flex w-fit max-w-full items-center gap-2.5 rounded-lg border border-line bg-raised px-3 py-2 text-left hover:bg-hover disabled:hover:bg-raised">
          <FileText className={clsx("size-5 shrink-0", pdf ? "text-danger" : "text-muted")} />
          <span className="flex min-w-0 flex-col">
            <span className="truncate">{data.name}</span>
            <span className="text-[11px] text-faint">{fmtSize(data.size)}{pdf ? " · PDF" : ""}</span>
          </span>
        </button>
      )}
      <Dialog open={big} onClose={() => setBig(false)} title={data.name} width={pdf ? 900 : 1100}
        footer={computer ? undefined : <button className="text-xs text-muted hover:text-fg" onClick={() => void botsApi.filePath(bot, data.file).then(openExternally)}>Open in its own app</button>}>
        <div className="flex justify-center">
          {error ? <span className="text-danger">{error}</span> : !url ? <Spinner /> : pdf ? <iframe title={data.name} src={url} className="h-[70vh] w-full rounded bg-white" /> : <img src={url} alt={text || data.name} className="max-h-[75vh] max-w-full object-contain" />}
        </div>
      </Dialog>
    </div>
  );
}
