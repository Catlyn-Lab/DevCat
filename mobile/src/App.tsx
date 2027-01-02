// DevCat Mobile: screen switch over the navigation stack, startup (paired computers, events),
// reconnecting when the app comes back to the foreground, and notification permission (the
// app's Rust side shows them while this page is off screen).
import { useEffect } from "react";
import { phone, startEvents } from "./lib/rpc";
import { startBots } from "./lib/bots";
import { parsePlace, routesOf, type Place } from "./lib/links";
import { loadMachines, nav, selectMachine, startStateEvents, toast, useApp } from "./lib/store";
import type { Route } from "./lib/types";
import { Conversation, NewChat, Sessions, Terminal, Transcript } from "./screens/agents";
import { Chats } from "./screens/chats";
import { Terminals } from "./screens/terminals";
import { AgentChat } from "./screens/agentchat";
import { ClaudeChat } from "./screens/claudechat";
import { SubAgentPage } from "./screens/subagents";
import { Browse, Data, Query, RedisKey, Row, Rows } from "./screens/data";
import { Activity, Help, MachineSettings, More, Notify, Tools } from "./screens/more";
import { FileView, Files, FilesHome } from "./screens/files";
import { BotAbout, BotChat, BotJob, BotRoom, BotStart, BotTeam, Bots } from "./screens/bots";
import { Git, GitHome } from "./screens/git";
import { Cluster, NetLog, Network, Pod } from "./screens/ops";
import { IS_MOCK, IS_WEB, isPairLink } from "./lib/env";
import { Computers, Pairing, Paste, Scan, WebLanding, Welcome, prefersApp } from "./screens/setup";
import { adoptCarried, appLink, carryPairing, pairedHostId, parseLink } from "./web/client";
import { McpAskCard } from "./mcpAsk";
import { Loading, OpenOffer, Toasts } from "./ui";

function screen(r: Route) {
  switch (r.s) {
    case "loading": return <Loading text="Starting…" />;
    case "welcome": return <Welcome />;
    case "weblanding": return <WebLanding link={r.link} />;
    case "scan": return <Scan />;
    case "paste": return <Paste link={r.link} />;
    case "pairing": return <Pairing link={r.link} addr={r.addr} />;
    case "computers": return <Computers />;
    case "agents": return <Chats />;
    case "terminals": return <Terminals />;
    case "terminal": return <Terminal key={r.id} id={r.id} />;
    case "newchat": return <NewChat cwd={r.cwd} />;
    case "sessions": return <Sessions cwd={r.cwd} />;
    case "conversation": return <Conversation cwd={r.cwd} session={r.session} />;
    case "transcript": return <Transcript cwd={r.cwd} sessionId={r.sessionId} title={r.title} />;
    case "subagent": return <SubAgentPage key={r.agentId} cwd={r.cwd} sessionId={r.sessionId} agentId={r.agentId} pty={r.pty} runId={r.runId} />;
    case "agentchat": return <AgentChat cwd={r.cwd} providerId={r.providerId} sessionId={r.sessionId} first={r.first} firstFiles={r.firstFiles} ghost={r.ghost} />;
    case "claudechat": return <ClaudeChat cwd={r.cwd} providerId={r.providerId} sessionId={r.sessionId} runId={r.runId} first={r.first} firstFiles={r.firstFiles} />;
    case "data": return <Data />;
    case "browse": return <Browse key={r.path.join("\u0000")} connId={r.connId} path={r.path} title={r.title} />;
    case "rows": return <Rows connId={r.connId} table={r.table} />;
    case "row": return <Row connId={r.connId} table={r.table} row={r.row} pk={r.pk} />;
    case "query": return <Query connId={r.connId} database={r.database} schema={r.schema} sql={r.sql} />;
    case "rediskey": return <RedisKey connId={r.connId} database={r.database} keyName={r.key} />;
    case "network": return <Network />;
    case "netlog": return <NetLog id={r.id} name={r.name} />;
    case "cluster": return <Cluster />;
    case "pod": return <Pod connId={r.connId} namespace={r.namespace} name={r.name} />;
    case "tools": return <Tools />;
    case "more": return <More />;
    case "notify": return <Notify />;
    case "help": return <Help />;
    case "activity": return <Activity />;
    case "machine": return <MachineSettings />;
    case "fileshome": return <FilesHome />;
    case "files": return <Files key={r.dir} dir={r.dir} root={r.root} />;
    case "file": return <FileView key={r.path} path={r.path} root={r.root} />;
    case "git": return r.cwd ? <Git key={r.cwd} cwd={r.cwd} /> : <GitHome />;
    case "bots": return <Bots />;
    case "botroom": return <BotRoom key={r.topic} topic={r.topic} item={r.item} botId={r.botId} tab={r.tab} />;
    case "botteam": return <BotTeam key={r.projectId} projectId={r.projectId} />;
    case "botchat": return <BotChat key={r.botId} botId={r.botId} item={r.item} tab={r.tab} />;
    case "botjob": return <BotJob key={r.job} botId={r.botId} job={r.job} />;
    case "botabout": return <BotAbout key={r.botId} botId={r.botId} />;
    case "botstart": return <BotStart />;
  }
}

/** Browser: a pairing link the QR code opened this page with (taken out of the address bar). */
function takeWebLink(): string | null {
  if (!IS_WEB) return null;
  const link = location.href;
  if (!isPairLink(link)) return null;
  history.replaceState(null, "", location.pathname);
  return link;
}

/** Browser: a link to a place this page was opened with (taken out of the address bar). */
function takeWebPlace(): Place | null {
  if (!IS_WEB) return null;
  const p = parsePlace(location.href);
  if (p) history.replaceState(null, "", location.pathname);
  return p;
}

/** A tap that came while the app was still starting: opened once it's ready. */
let pending: Place | null = null;
let booted = false;

/** Open what a link or a notification names, if this phone is paired with its computer. */
function openPlace(p: Place): boolean {
  if (!booted) { pending = p; return true; }
  const { machines, current } = useApp.getState();
  if (p.host && !machines.some((m) => m.id === p.host)) {
    toast(`That is on a computer this ${IS_WEB ? "browser" : "phone"} isn't paired with. Pair it in DevCat → Mobile pairing first.`, "err");
    return false;
  }
  if (p.host && p.host !== current) selectMachine(p.host);
  const to = routesOf(p);
  if (to) nav.reset(to);
  return !!to;
}

/** Startup is over (whichever way it went): a tap that came meanwhile opens now. */
function ready() {
  booted = true;
  if (pending) { const p = pending; pending = null; openPlace(p); }
}

/** App: a devcat://pair link it was opened with (from the web page's "Open in DevCat app"), or one that
 *  opens a place (a notification, a bot's message). */
async function watchDeepLinks() {
  if (IS_WEB) return;
  const NEWEST = "devcat.lastOpened";
  try {
    const dl = await import("@tauri-apps/plugin-deep-link");
    const go = (urls: string[] | null | undefined) => {
      const place = urls?.map(parsePlace).find((x) => !!x);
      if (place) {
        // (the plugin gives the last link again when the page is loaded anew, and Android when the app
        // is opened from the recent ones: a notification's opens once)
        if (place.n) {
          if (Number(place.n) <= Number(localStorage.getItem(NEWEST) ?? 0)) return;
          localStorage.setItem(NEWEST, place.n);
        }
        return void openPlace(place);
      }
      const u = urls?.find(isPairLink);
      if (u) nav.push({ s: "pairing", link: u });
    };
    go(await dl.getCurrent());
    await dl.onOpenUrl(go);
  } catch { /* not available (browser bridge, desktop dev) */ }
}

async function boot() {
  await startEvents();
  startStateEvents();
  startBots();
  if (IS_WEB) adoptCarried();
  const place = takeWebPlace();
  const webLink = takeWebLink();
  if (IS_WEB) carryPairing();
  // Android: start staying connected in the background if it's on (only while on screen).
  if (!IS_WEB) void phone.background().catch(() => {});
  const [info, machines] = await Promise.all([phone.info(), loadMachines()]);
  useApp.setState({ info });
  if (webLink) {
    const l = parseLink(webLink);
    // Already paired with this computer in this browser: just open it, unless the computer no
    // longer knows that pairing (then it's forgotten, and this new code pairs again).
    if (l && pairedHostId() === l.id && (await phone.connect(l.id).then(() => true, () => pairedHostId() === l.id))) {
      // open it below
    } else if (l && prefersApp()) {
      location.href = appLink(l);
      nav.reset([{ s: "weblanding", link: webLink }]);
      return;
    } else {
      nav.reset([{ s: "weblanding", link: webLink }]);
      return;
    }
  }
  void watchDeepLinks();
  // (open.html asked first: whoever comes here wants the browser. `ready` opens it)
  if (place) pending = place;
  if (machines.length === 0) {
    nav.reset([{ s: "welcome" }]);
    return;
  }
  const last = useApp.getState().current;
  const pick = machines.find((m) => m.id === last) ?? machines[0];
  selectMachine(pick.id);
  nav.reset([{ s: "computers" }, { s: "agents" }]);
  if (IS_MOCK) mockStart();
}

/** Mock mode: `?stack=[{"s":"terminal","id":"T1"}]` opens those screens over the start one. */
function mockStart() {
  try {
    const extra = JSON.parse(new URLSearchParams(location.search).get("stack") ?? "[]") as Route[];
    if (extra.length) nav.reset([...useApp.getState().stack, ...extra]);
  } catch { /* a bad stack: stay on the start screen */ }
}

export function App() {
  const stack = useApp((s) => s.stack);
  useEffect(() => {
    void boot().finally(ready);
    void import("@tauri-apps/plugin-notification").then(async (n) => {
      // a tapped notification opens its chat or terminal
      void n.onAction((e) => {
        // (iOS; on Android it's a devcat://open link, KeepAlivePlugin.kt)
        const open = e.notification?.extra?.open as Place | undefined;
        if (open) openPlace(open);
      }).catch(() => {});
      if (!(await n.isPermissionGranted())) await n.requestPermission();
    }).catch(() => {});
    const visible = (v: boolean) => { if (!IS_WEB) void phone.visible(v).catch(() => {}); };
    visible(!document.hidden);
    // Back from the background: keep the connections that still answer, replace the others
    // (dropping them all made every return a reconnect). A network change: start fresh ones.
    let hiddenAt = 0;
    const onVis = () => {
      visible(!document.hidden);
      if (document.hidden) { hiddenAt = Date.now(); return; }
      if (Date.now() - hiddenAt > 20_000) void phone.resume().catch(() => phone.networkChanged());
    };
    const onOnline = () => void phone.networkChanged();
    document.addEventListener("visibilitychange", onVis);
    window.addEventListener("online", onOnline);
    return () => { document.removeEventListener("visibilitychange", onVis); window.removeEventListener("online", onOnline); };
  }, []);
  const r = stack[stack.length - 1];
  return (
    <>
      <div className="h-full" key={stack.length + r.s + (r.s === "claudechat" ? (r.runId ?? "") : r.s === "agentchat" && !r.started ? (r.sessionId ?? "") : "")}>{screen(r)}</div>
      <OpenOffer />
      <McpAskCard />
      <Toasts />
    </>
  );
}
