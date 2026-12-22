// The Console · Network drawer under the reviewed page: what the page logged and requested, exactly
// as an agent's review_console / review_network read it (credentials are already hidden).
import clsx from "clsx";
import { ChevronDown, ChevronUp } from "lucide-react";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useEffect, useRef, useState } from "react";
import { api, errMsg } from "../../lib/api";
import type { ReviewLogCounts, ReviewRequest, ReviewRequestDetail } from "../../lib/types";
import { EMPTY, merge, shortUrl, shownConsole, shownNetwork, size, statusText, type Level, type PageLog } from "./log";

type View = "console" | "network";

const timeOf = (ms: number) => new Date(ms).toLocaleTimeString([], { hour12: false });

export function LogDrawer({ id }: { id: string }) {
  const [view, setView] = useState<View | null>(null); // null: closed
  const [counts, setCounts] = useState<ReviewLogCounts | null>(null);
  const [log, setLog] = useState<PageLog>(EMPTY);
  const [error, setError] = useState<string | null>(null);
  const [level, setLevel] = useState<Level>("all");
  const [failed, setFailed] = useState(false);
  const [find, setFind] = useState("");

  useEffect(() => {
    const off = getCurrentWebviewWindow().listen<ReviewLogCounts & { id: string }>("review://log", ({ payload: p }) => {
      if (p.id === id) setCounts(p);
    });
    return () => void off.then((f) => f()).catch(() => {});
  }, [id]);

  // open: read what is new, one call at a time (the page may log all the time)
  const last = useRef(0);
  const busy = useRef(false);
  const again = useRef(false);
  const open = view !== null;
  useEffect(() => {
    if (!open) return;
    const read = () => {
      if (busy.current) { again.current = true; return; }
      busy.current = true;
      api.reviewLog(id, last.current).then(
        (part) => {
          last.current = Math.max(last.current, part.last);
          setLog((l) => merge(l, part));
          setCounts(part.counts);
          setError(null);
        },
        (e) => setError(errMsg(e)),
      ).finally(() => {
        busy.current = false;
        if (again.current) { again.current = false; read(); }
      });
    };
    read();
  }, [id, open, counts?.console, counts?.network, counts?.section, counts?.last]);

  const pick = (v: View) => setView((now) => (now === v ? null : v));
  const errors = counts?.errors ?? 0;
  return (
    <section className={clsx("flex shrink-0 flex-col border-t border-line bg-panel", open && "h-64")}>
      <div className="flex h-7 shrink-0 items-center gap-1 px-2 text-xs">
        {(["console", "network"] as const).map((v) => (
          <button key={v} type="button" aria-pressed={view === v} onClick={() => pick(v)}
            className={clsx("rounded px-2 py-0.5 hover:bg-hover", view === v ? "font-semibold text-fg" : "text-muted")}>
            {v === "console" ? "Console" : "Network"}
          </button>
        ))}
        {errors > 0 && (
          <span title="Console errors and failed requests since the page loaded"
            className="rounded-full bg-danger/15 px-1.5 text-[11px] font-semibold text-danger">{errors > 99 ? "99+" : errors}</span>
        )}
        {open && (
          <>
            {view === "console" ? (
              <select aria-label="Level" value={level} onChange={(e) => setLevel(e.target.value as Level)}
                className="ml-2 h-5 rounded border border-line bg-app px-1 text-[11px]">
                <option value="all">All levels</option>
                <option value="warn">Warnings and errors</option>
                <option value="error">Errors</option>
              </select>
            ) : (
              <label className="ml-2 flex items-center gap-1 text-[11px] text-muted">
                <input type="checkbox" checked={failed} onChange={(e) => setFailed(e.target.checked)} /> Failed only
              </label>
            )}
            <input value={find} onChange={(e) => setFind(e.target.value)} placeholder="Filter" spellCheck={false}
              className="h-5 w-48 rounded border border-line bg-app px-1.5 text-[11px] focus:border-accent focus:outline-none" />
            {error && <span className="truncate text-[11px] text-danger" title={error}>{error}</span>}
          </>
        )}
        <button type="button" title={open ? "Close" : "Open"} className="ml-auto rounded p-0.5 text-muted hover:bg-hover hover:text-fg"
          onClick={() => setView(open ? null : "console")}>
          {open ? <ChevronDown className="size-3.5" /> : <ChevronUp className="size-3.5" />}
        </button>
      </div>
      {view === "console" && <ConsoleList log={log} level={level} find={find} />}
      {view === "network" && <NetworkList id={id} log={log} failed={failed} find={find} />}
    </section>
  );
}

/** Keeps the newest line in view while the list is scrolled to its end. */
function useFollow(n: number) {
  const ref = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  useEffect(() => { const el = ref.current; if (el && atEnd.current) el.scrollTop = el.scrollHeight; }, [n]);
  const onScroll = () => { const el = ref.current; if (el) atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24; };
  return { ref, onScroll };
}

const Reloaded = () => <div className="border-b border-line bg-app px-3 py-0.5 text-[11px] text-faint">Page loaded again</div>;

function ConsoleList({ log, level, find }: { log: PageLog; level: Level; find: string }) {
  const list = shownConsole(log.console, level, find);
  const follow = useFollow(list[list.length - 1]?.id ?? 0);
  return (
    <div {...follow} className="selectable min-h-0 flex-1 overflow-auto border-t border-line font-mono text-[11px]">
      {!list.length && <div className="p-3 font-sans text-xs text-muted">{log.console.length ? "Nothing matches the filter." : "The page hasn't logged anything."}</div>}
      {list.map((e, i) => (
        <div key={e.id}>
          {i > 0 && list[i - 1].section !== e.section && <Reloaded />}
          <div className={clsx("flex gap-2 border-b border-line/60 px-3 py-0.5",
            e.level === "error" && "bg-danger/10 text-danger", e.level === "warn" && "bg-warn/10 text-warn", e.level === "debug" && "text-muted")}>
            <span className="shrink-0 text-faint">{timeOf(e.time)}</span>
            <span className="min-w-0 flex-1 whitespace-pre-wrap break-words">{e.text}</span>
            {e.at && <span className="max-w-56 shrink-0 truncate text-faint" title={e.at}>{e.at}</span>}
          </div>
        </div>
      ))}
    </div>
  );
}

function NetworkList({ id, log, failed, find }: { id: string; log: PageLog; failed: boolean; find: string }) {
  const list = shownNetwork(log.network, failed, find);
  const follow = useFollow(list[list.length - 1]?.id ?? 0);
  const [open, setOpen] = useState<number | null>(null);
  const shown = open === null ? undefined : log.network.find((r) => r.id === open);
  return (
    <div className="flex min-h-0 flex-1 border-t border-line">
      <div {...follow} className="min-w-0 flex-1 overflow-auto font-mono text-[11px]">
        {!list.length && <div className="p-3 font-sans text-xs text-muted">{log.network.length ? "Nothing matches the filter." : "The page hasn't requested anything."}</div>}
        {list.map((r, i) => (
          <div key={r.id}>
            {i > 0 && list[i - 1].section !== r.section && <Reloaded />}
            <button type="button" title={r.url} onClick={() => setOpen(open === r.id ? null : r.id)}
              className={clsx("flex w-full gap-2 border-b border-line/60 px-3 py-0.5 text-left hover:bg-hover", open === r.id && "bg-hover", r.failed && "text-danger")}>
              <span className="w-12 shrink-0">{r.method}</span>
              <span className="min-w-0 flex-1 truncate">{shortUrl(r.url)}</span>
              <span className="max-w-32 shrink-0 truncate">{statusText(r)}</span>
              <span className="w-16 shrink-0 text-right text-faint">{r.ms === null ? "" : `${r.ms} ms`}</span>
              <span className="w-16 shrink-0 text-right text-faint">{size(r.size)}</span>
              <span className="w-16 shrink-0 truncate text-faint">{r.kind}</span>
            </button>
          </div>
        ))}
      </div>
      {shown && <RequestDetail key={shown.id} id={id} request={shown} />}
    </div>
  );
}

function RequestDetail({ id, request }: { id: string; request: ReviewRequest }) {
  const [d, setD] = useState<ReviewRequestDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let gone = false;
    api.reviewRequest(id, request.id).then((x) => { if (!gone) setD(x); }, (e) => { if (!gone) setError(errMsg(e)); });
    return () => { gone = true; };
  }, [id, request.id]);
  const headers = (title: string, list: [string, string][]) => (
    <>
      <div className="mt-2 font-sans font-semibold text-muted">{title}</div>
      {list.length ? list.map(([k, v], i) => <div key={i} className="break-all"><span className="text-muted">{k}:</span> {v}</div>) : <div className="text-faint">None known</div>}
    </>
  );
  return (
    <div className="selectable w-1/2 min-w-0 overflow-auto border-l border-line p-2 font-mono text-[11px]">
      <div className="break-all">{request.method} {request.url}</div>
      {error && <div className="mt-1 text-danger">{error}</div>}
      {d && (
        <>
          {headers("Request headers the page set", d.requestHeaders)}
          {headers("Response headers", d.responseHeaders)}
          <div className="mt-2 font-sans font-semibold text-muted">Response body{d.body !== null && d.bodyCut ? " (the first 32 KB)" : ""}</div>
          {d.body !== null
            ? <pre className="whitespace-pre-wrap break-words">{d.body}</pre>
            : <div className="text-faint">{d.bodyCut ? "Not kept any more" : "Not kept: only text the page's own site answered to the page's code is"}</div>}
        </>
      )}
    </div>
  );
}
