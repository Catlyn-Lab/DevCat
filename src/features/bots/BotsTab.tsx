// A tab of the bots area: the project's Admin with the map and the memory, or one
// bot's chat and settings. A project without a folder starts with choosing one.
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import clsx from "clsx";
import { Bot as BotIcon, FolderOpen, Radar } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button, Input, Spinner } from "../../components/ui";
import type { Tab } from "../../tabs/types";
import { useConnections } from "../../store/connections";
import { useTabs } from "../../store/tabs";
import { useComputers } from "../computers/store";
import { basename } from "../files/format";
import { act, loadState, openAdmin, openBot, useBots, useUnreachable, type BotView as View } from "./store";
import { Chat } from "./Chat";
import { Details } from "./Details";
import { MapView, type Placed } from "./MapView";
import { MemoryView } from "./MemoryView";
import { Setup } from "./Setup";
import { TopicView } from "./TopicView";
import { Dot, statusText } from "./parts";

export default function BotsTab({ tab }: { tab: Tab }) {
  const t = tab as Extract<Tab, { type: "bots" }>;
  return t.topic ? <TopicView tab={tab} topic={t.topic} /> : <BotView tab={tab} t={t} />;
}

function BotView({ tab, t }: { tab: Tab; t: Extract<Tab, { type: "bots" }> }) {
  const computer = t.computer ?? null;
  const states = useBots((s) => s.states);
  const error = useBots((s) => s.error);
  const state = states[computer ?? ""];
  const computers = useComputers((s) => s.computers);
  const unreached = useUnreachable(computer);
  const [details, setDetails] = useState<string | null>(null);
  useEffect(() => { if (!state) void loadState(computer); }, [computer]); // eslint-disable-line react-hooks/exhaustive-deps
  const bot = state?.bots.find((b) => b.id === t.botId);
  useEffect(() => { if (bot && !bot.admin && tab.title !== bot.name) useTabs.getState().update(tab.id, { title: bot.name }); }, [bot?.name]); // eslint-disable-line react-hooks/exhaustive-deps
  // the project's bots here and on the other computers (a project is the same by its name)
  const placed = useMemo<Placed[]>(() => (!bot ? [] : Object.entries(states).flatMap(([c, s]) => s.bots
    .filter((b) => (c === (computer ?? "") ? b.projectId === bot.projectId : b.project.toLowerCase() === bot.project.toLowerCase() && !b.admin))
    .map((b) => ({ bot: b, computer: c || null, where: c ? computers.find((x) => x.id === c)?.name ?? "another computer" : "this computer" })))), [states, bot, computer, computers]);

  if (!t.botId) return <Start projectId={t.projectId} tabId={tab.id} />;
  if (!state) return <div className="flex h-full items-center justify-center text-muted">{error ?? <Spinner />}</div>;
  if (!bot) return <div className="flex h-full items-center justify-center text-muted">This bot isn't there any more.</div>;

  const view: View = t.view ?? "chat";
  const views: [View, string][] = computer ? [["chat", "Chat"]] : bot.admin ? [["chat", "Chat"], ["map", "Map and hours"], ["memory", "Memory"], ["setup", "Settings"]] : [["chat", "Chat"], ["setup", "Settings"]];
  const others = placed.filter((p) => !p.bot.admin);
  const team = bot.admin && !computer ? others : [];
  const away = others.filter((p) => p.computer !== computer).length;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-10 shrink-0 items-center gap-2.5 border-b border-line px-4">
        {!bot.admin && <Dot status={unreached ? "paused" : bot.status} />}
        <span className="font-semibold">{bot.admin ? bot.project : bot.name}</span>
        <span className="min-w-0 flex-1 truncate text-xs text-muted" title={bot.role}>{bot.admin ? (others.length ? `Admin and ${others.length} bot${others.length === 1 ? "" : "s"}${away ? `, ${away} on other computers` : ""}` : "The Admin, no bots yet") : `${unreached ? "can't be reached now" : statusText(bot)}${bot.role ? ` · ${bot.role}` : ""}`}</span>
        {computer && <span className="text-xs text-faint">on {computers.find((x) => x.id === computer)?.name}</span>}
        {views.length > 1 && <div className="flex rounded-md border border-line p-0.5">{views.map(([v, l]) => <button key={v} onClick={() => useTabs.getState().update(tab.id, { view: v } as never)} className={clsx("h-6 rounded px-2.5 text-xs", v === view ? "bg-raised text-fg" : "text-muted hover:text-fg")}>{l}</button>)}</div>}
      </div>
      <div className="flex min-h-0 flex-1">
        <div className="min-w-0 flex-1">
          {view === "map" ? <MapView placed={placed} jobs={state.jobs} onOpen={(p) => openBot(p.bot, p.computer)} />
            : view === "memory" ? <MemoryView folder={bot.folder} project={bot.project} />
            : view === "setup" ? <Setup bot={bot} state={state} />
            : <Chat key={bot.id} bot={bot} computer={computer} team={team} onDetails={setDetails} starters={bot.admin ? (team.length ? ["What is everyone doing?", "I need a new bot"] : ["I need a new bot", "Which bots would help this project?"]) : []} />}
        </div>
        {details && view === "chat" && <div className="w-[44%] min-w-80 shrink-0"><Details key={details} job={details} bot={bot} computer={computer} onClose={() => setDetails(null)} /></div>}
      </div>
    </div>
  );
}

/** First steps: the project and its folder. The chat opens once both are there. */
function Start({ projectId, tabId }: { projectId: string; tabId: string }) {
  const projects = useConnections((s) => s.projects);
  const [picked, setPicked] = useState(projectId);
  const project = projects.find((p) => p.id === picked);
  const [folder, setFolder] = useState("");
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const dir = folder || project?.folders?.[0] || "";
  const pick = async () => {
    const d = await pickFolder({ directory: true, title: "The project's folder" }).catch(() => null);
    if (typeof d === "string") { setFolder(d); if (!project && !name) setName(basename(d)); }
  };
  const go = async () => {
    setBusy(true);
    await act(async () => {
      const { saveProject } = useConnections.getState();
      const p = project ? await saveProject({ ...project, folders: [dir, ...(project.folders ?? []).filter((f) => f !== dir)] }) : await saveProject({ name: name.trim(), folders: [dir] });
      await openAdmin(p);
      useTabs.getState().close(tabId);
    });
    setBusy(false);
  };
  return (
    <div className="flex h-full items-center justify-center overflow-y-auto p-6">
      <div className="flex w-full max-w-lg flex-col gap-4">
        <div className="flex items-center gap-2 text-[15px] font-semibold"><BotIcon className="size-5 text-accent" />Bots work on a project</div>
        <p className="text-muted">Choose the project's folder and give it a name. Then its Admin is there, and you tell it in a chat which bots you need.</p>
        <div className="flex flex-col gap-3 rounded-lg border border-accent/40 bg-accent/5 p-4">
          {projects.length > 0 && (
            <label className="flex flex-col gap-1 text-xs text-muted">Project
              <select value={picked} onChange={(e) => { setPicked(e.target.value); setFolder(""); }} className="h-7 rounded-md border border-line bg-app px-2 text-[13px] text-fg"><option value="">A new project</option>{projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}</select>
            </label>
          )}
          <div className="flex flex-col gap-1 text-xs text-muted">Folder<Button className="!h-8 !justify-start" onClick={() => void pick()}><FolderOpen className="size-3.5 text-muted" /><span className={clsx("truncate", !dir && "text-faint")}>{dir || "Choose the folder the bots work in"}</span></Button></div>
          {!project && <label className="flex flex-col gap-1 text-xs text-muted">Name<Input value={name} placeholder="Shop" onChange={(e) => setName(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && dir && name.trim()) void go(); }} /></label>}
          <Button variant="primary" className="self-start" loading={busy} disabled={!dir || (!project && !name.trim())} onClick={() => void go()}>{project ? "Go on" : "Create the project"}</Button>
        </div>
        <button className="flex items-center gap-1.5 self-start text-xs text-muted hover:text-fg" onClick={() => useBots.setState({ finding: true })}><Radar className="size-3.5" />Do you have bots on this computer already? Find them</button>
      </div>
    </div>
  );
}

