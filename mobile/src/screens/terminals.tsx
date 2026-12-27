// Terminal (the second tab): every terminal on the computer, agents and plain shells, and new
// ones: a shell or an agent (Claude Code, Antigravity…) in a project folder. Opening one shows it live (agents.tsx Terminal).
import { CheckCircle2, ChevronRight, Laptop, Plus, Smartphone, Sparkles, TerminalSquare } from "lucide-react";
import clsx from "clsx";
import { useEffect, useState } from "react";
import { launchModeArgs, launchModes } from "../../../src/features/computers/running";
import { isAgentTerminal } from "../lib/agentkind";
import { useTermTitles } from "../lib/titles";
import { host, nav, refreshAgents, toastErr, useApp } from "../lib/store";
import type { PtyInfo } from "../lib/types";
import { Confirm, Empty, Loading, Screen, Section, Sheet, Spinner, ago, duration, folderName } from "../ui";
import { termSize } from "./agents";
import { AgentRows, FolderSheet, cwdOf, startAgent, useAgentChoices, useProjects, type AgentChoice } from "./chats";
import { ProjectBar } from "./focus";
import { claim, focusFolders, focusedProject, useFocus, useInFocus } from "../lib/focus";

export function Terminals() {
  const terms = useApp((s) => s.terms);
  const loaded = useApp((s) => s.loaded);
  const agents = useApp((s) => s.agents);
  const conn = useApp((s) => s.conn[s.current ?? ""]);
  const readonly = useApp((s) => s.machines.find((m) => m.id === s.current)?.access === "readonly");
  const projects = useProjects();
  const shown = useInFocus();
  const focusName = focusedProject(useFocus())?.name;
  const [pick, setPick] = useState<"shell" | "agent" | null>(null);
  // the folder chosen for a new agent, until the agent is chosen too
  const [agentIn, setAgentIn] = useState<string | null>(null);
  const choices = useAgentChoices();
  const [busy, setBusy] = useState(false);
  const titles = useTermTitles();
  /** What a new agent may do without asking (`launchModes`); chosen each time, never remembered. */
  const [mode, setMode] = useState("");
  const [askBypass, setAskBypass] = useState(false);
  const allows = (c: AgentChoice) => !mode || launchModes(c.kind ?? "").some((m) => m.value === mode);
  useEffect(() => {
    void refreshAgents();
    const t = setInterval(() => { if (!document.hidden) void refreshAgents(); }, 15_000);
    return () => clearInterval(t);
  }, []);
  const online = conn?.state === "online";

  const open = async (cwd: string) => {
    claim(cwd);
    setBusy(true);
    try {
      const { cols, rows } = termSize();
      const info = await host<PtyInfo>("pty_open", { cwd, program: null, args: [], cols, rows, providerId: null });
      useApp.setState({ terms: [...useApp.getState().terms.filter((t) => t.id !== info.id), info] });
      nav.push({ s: "terminal", id: info.id });
    } catch (e) {
      toastErr(e);
    } finally {
      setBusy(false);
    }
  };

  // any agent connection (Claude Code accounts, Antigravity, Codex…), in a terminal or as a chat
  const startIn = async (cwd: string, c: AgentChoice) => {
    setAgentIn(null);
    setBusy(true);
    try {
      await startAgent(cwd, c, "", [], true, launchModeArgs({ kind: c.kind ?? "custom", args: c.args ?? [] }, mode)); // the Terminal tab opens terminals
    } catch (e) {
      toastErr(e);
    } finally {
      setBusy(false);
    }
  };

  const newest = (a: PtyInfo, b: PtyInfo) => b.startedAt - a.startedAt;
  const shells = terms.filter((t) => !isAgentTerminal(t) && shown(t.cwd)).sort(newest);
  const agentTerms = terms.filter((t) => isAgentTerminal(t) && shown(cwdOf(t, agents[t.id]))).sort(newest);

  return (
    <Screen title="Terminal" sub="Runs on the computer" tab="terminals" className="space-y-3 p-3">
      <ProjectBar />
      {!readonly && (
        <div className="grid grid-cols-2 gap-2">
          <NewButton icon={<TerminalSquare className="size-5" />} title="New terminal" meta="A shell in a folder" disabled={!online || busy} onClick={() => setPick("shell")} />
          <NewButton icon={<Sparkles className="size-5 text-accent" />} title="New agent" meta="Claude Code, Antigravity…" disabled={!online || busy} onClick={() => setPick("agent")} />
        </div>
      )}
      {busy && <div className="flex items-center gap-2 text-[13px] text-muted"><Spinner />Opening…</div>}

      {shells.length > 0 && <Section>Shells</Section>}
      {shells.map((t) => (
        <TermRow key={t.id} t={t} title={titles[t.id] ?? (folderName(t.cwd) || t.cwd)} meta={`${t.program} · ${titles[t.id] ? folderName(t.cwd) : t.cwd}`} right={ago(t.startedAt)} />
      ))}

      {agentTerms.length > 0 && <Section>Agents</Section>}
      {agentTerms.map((t) => {
        const a = agents[t.id];
        const state = a?.status === "waiting" ? <span className="text-warn">needs you</span> : a?.status === "working" ? <span className="text-warn">working {duration(Date.now() - a.since)}</span> : a ? <span className="text-ok">done</span> : t.program;
        const dir = folderName(cwdOf(t, a));
        return <TermRow key={t.id} t={t} title={titles[t.id] ?? dir} meta={<>{state} · {titles[t.id] ? dir : t.program}</>} right={ago(t.startedAt)} done={a?.status === "idle"} />;
      })}

      {online && !loaded && <Loading />}
      {online && loaded && shells.length + agentTerms.length === 0 && (
        <Empty icon={<TerminalSquare className="size-8" />} title={focusName ? `No terminals in ${focusName}` : "No terminals open"}>{focusName ? `Terminals in its folders show here. The folder you open one in becomes part of ${focusName}.` : "Open a shell or an agent in one of your projects. It keeps running on the computer when you close this app."}</Empty>
      )}
      {readonly && <div className="rounded-lg bg-hover px-3 py-2 text-center text-[12px] text-muted">Read-only access: you can watch terminals but not open or type in them.</div>}

      <FolderSheet open={pick !== null} value={focusFolders()[0] ?? projects.sorted[0]?.cwd ?? ""} title={pick === "agent" ? "Start an agent in" : "Open a terminal in"}
        onClose={() => setPick(null)} onPick={(cwd) => { if (pick === "agent") { setMode(""); setAgentIn(cwd); } else void open(cwd); }} />
      <Sheet open={agentIn !== null} onClose={() => setAgentIn(null)} title={`New agent in ${folderName(agentIn)}`}>
        <Section>Permissions</Section>
        <div className="grid grid-cols-2 gap-2">
          {launchModes("claude").map((m) => (
            <button key={m.value} aria-pressed={mode === m.value} onClick={() => (m.value === "bypass" && mode !== "bypass" ? setAskBypass(true) : setMode(m.value))}
              className={clsx("min-h-11 rounded-xl border px-3 py-2 text-[13.5px] font-semibold active:bg-hover", mode !== m.value ? "border-line bg-raised text-muted" : m.value === "bypass" ? "border-warn bg-warn/15 text-warn" : "border-accent bg-accent/10 text-accent", m.value === "bypass" && "col-span-2")}>
              {m.label}
            </button>
          ))}
        </div>
        <p className="text-[12px] text-muted">{mode === "bypass" ? "It never asks: edits and commands run right away." : mode === "acceptEdits" ? "It edits files without asking, and asks before commands." : mode === "plan" ? "It proposes a plan first; nothing changes until you approve it." : mode === "auto" ? "It decides itself which steps are safe to run without asking." : "The agent's own setting on the computer applies."}</p>
        <Section>Start</Section>
        <AgentRows choices={choices.filter((c) => !c.chat && allows(c))} onPick={(c) => void startIn(agentIn ?? "", c)} />
        {!mode && <AgentRows choices={choices.filter((c) => c.chat)} onPick={(c) => void startIn(agentIn ?? "", c)} />}
      </Sheet>
      <Confirm open={askBypass} danger title="Bypass permissions?" confirm="Bypass permissions" onCancel={() => setAskBypass(false)} onConfirm={() => { setAskBypass(false); setMode("bypass"); }}>
        The agent will edit files and run commands on the computer without asking, until it ends.
      </Confirm>
    </Screen>
  );
}

function NewButton({ icon, title, meta, disabled, onClick }: { icon: React.ReactNode; title: string; meta: string; disabled: boolean; onClick: () => void }) {
  return (
    <button disabled={disabled} onClick={onClick} className="flex flex-col items-start gap-1.5 rounded-2xl border border-line bg-raised p-3 text-left active:bg-hover disabled:opacity-50">
      <span className="flex size-9 items-center justify-center rounded-full bg-hover">{icon}</span>
      <span className="flex items-center gap-1 font-semibold"><Plus className="size-3.5" />{title}</span>
      <span className="text-[11.5px] text-muted">{meta}</span>
    </button>
  );
}

function TermRow({ t, title, meta, right, done }: { t: PtyInfo; title: React.ReactNode; meta: React.ReactNode; right: string; done?: boolean }) {
  return (
    <button onClick={() => nav.push({ s: "terminal", id: t.id })} className="flex w-full items-center gap-3 rounded-xl bg-raised px-3 py-2.5 text-left active:bg-hover">
      <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-term font-mono text-[12px] text-ok">{done ? <CheckCircle2 className="size-4" /> : "›_"}</span>
      <span className="min-w-0 flex-1"><span className="line-clamp-2 leading-snug font-semibold break-words">{title}</span><span className="block truncate text-[12px] text-muted">{meta}</span></span>
      <span className="flex shrink-0 items-center gap-1 text-[11px] text-faint">{t.origin.startsWith("phone:") ? <Smartphone className="size-3" /> : <Laptop className="size-3" />}{right}</span>
      <ChevronRight className="size-4 shrink-0 text-faint" />
    </button>
  );
}
