// Git: what changed in a project on the computer, each file's diff, commit and push. The computer
// decides what a phone may do (src-tauri/src/remote/git.rs): a commit has the ticked files only, and
// a push sends the current branch to the branch of the same name.
import clsx from "clsx";
import { Check, ChevronRight, CloudUpload, FolderGit2, GitBranch, GitCommitHorizontal, RefreshCw, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { focusFolders, useFocus, useInFocus } from "../lib/focus";
import { diffRows } from "../lib/gitdiff";
import { errMsg, tooOld } from "../lib/rpc";
import { host, nav, toast, useApp, useKept } from "../lib/store";
import type { ClaudeProject } from "../lib/types";
import { Btn, Confirm, Empty, ErrorBox, IconBtn, Item, Loading, Note, Screen, Section, Spinner, TextArea, ago, folderName, useLoad } from "../ui";
import { FileLink } from "./agentchat";
import { ProjectBar } from "./focus";

interface Changed { path: string; oldPath: string | null; kind: "modified" | "new" | "deleted" | "renamed" | "conflict"; additions: number | null; deletions: number | null; /** The file as it was when this was read: a commit sends it back. */ seen: string }
interface PushTo { remote: string; branch: string; exists: boolean; ahead: number; behind: number; commits: { short: string; subject: string }[] }
interface GitState { root: string; branch: string | null; head: string | null; files: Changed[]; total: number; operation: string | null; push: PushTo | null }
interface GitRepo { path: string; name: string; rel: string; branch?: string | null; changes: number; ahead: number; error?: string | null }

const git = <T,>(cmd: string, args: Record<string, unknown>) => host<T>(cmd, args).catch((e) => { throw tooOld(e); });
const plural = (n: number, what: string) => `${n} ${what}${n === 1 ? "" : "s"}`;
const KIND: Record<Changed["kind"], [string, string]> = {
  modified: ["M", "text-warn"], new: ["N", "text-ok"], deleted: ["D", "text-danger"], renamed: ["R", "text-info"], conflict: ["!", "text-danger"],
};
/** Branches a whole team usually builds from. */
const SHARED = /^(main|master|trunk|develop|production|release([/-].*)?)$/;

/** The computer goes on with a commit or push when the phone loses it: whether it was done isn't known. */
function lost(e: unknown, what: string): string | null {
  const s = useApp.getState();
  if (s.conn[s.current ?? ""]?.state === "online" && !/^(disconnected from the computer|not connected|connection error:|the computer closed the connection)/i.test(errMsg(e))) return null;
  return `The connection was lost during the ${what}, so it may be done or not. Look at the state here once you are connected again.`;
}

/** Git's words for the refusals people meet, in plain ones. */
function pushProblem(e: unknown): string {
  const m = errMsg(e);
  if (/fetch first|non-fast-forward|\[rejected\]/i.test(m)) return "The remote has commits that this computer doesn't have. Pull them on the computer, or ask the agent to do it, then push again.";
  if (/could not read (Username|Password)|Permission denied|Authentication failed|terminal prompts disabled/i.test(m)) return `The computer couldn't sign in to the remote.\n${m}`;
  return m;
}

// ------------------------------------------------------------------ which folder

/** Without a folder: the projects to pick from. */
export function GitHome() {
  const projects = useLoad(() => host<ClaudeProject[]>("claude_projects"), []);
  const terms = useApp((s) => s.terms);
  const agents = useApp((s) => s.agents);
  const shown = useInFocus();
  const own = focusFolders(useFocus());
  const active = [...new Set(terms.map((t) => agents[t.id]?.cwd || t.cwd))].filter((d) => shown(d) && !own.includes(d));
  const recent = [...(projects.data ?? [])].sort((a, b) => (b.lastActive ?? "").localeCompare(a.lastActive ?? "")).filter((p) => !own.includes(p.cwd) && !active.includes(p.cwd)).slice(0, 20);
  const row = (d: string, meta = d) => <Item key={d} icon={<FolderGit2 className="size-5 text-accent" />} title={folderName(d)} meta={meta} onClick={() => nav.push({ s: "git", cwd: d })} chevron />;
  return (
    <Screen title="Git" sub="Changes, commit and push">
      <ProjectBar />
      {own.length > 0 && <Section>Project folders</Section>}
      {own.map((d) => row(d))}
      {active.length > 0 && <Section>Where agents run now</Section>}
      {active.map((d) => row(d))}
      <Section>Recent projects</Section>
      {projects.loading ? <Loading /> : projects.error ? <ErrorBox error={projects.error} onRetry={projects.reload} /> : recent.length === 0 ? <Empty title="No recent projects" />
        : recent.map((p) => row(p.cwd, `${p.cwd}${p.lastActive ? ` · ${ago(p.lastActive)}` : ""}`))}
    </Screen>
  );
}

/** A folder that isn't in a repository itself: the ones in it. */
function Repos({ cwd }: { cwd: string }) {
  const repos = useLoad(() => git<GitRepo[]>("git_repos", { cwd }), [cwd]);
  if (repos.error) return <ErrorBox error={repos.error} onRetry={repos.reload} />;
  if (!repos.data) return <Loading text="Looking for repositories…" />;
  if (!repos.data.length) return <Empty icon={<FolderGit2 className="size-8" />} title="No Git repository here">This folder isn't in a repository, and none is inside it.</Empty>;
  return (
    <>
      <Section>Repositories in this folder</Section>
      {repos.data.map((r) => (
        <Item key={r.path} icon={<FolderGit2 className="size-5 text-accent" />} title={r.name} meta={r.error ?? `${r.rel} · ${r.branch ?? "no branch"}`} chevron
          right={<span className="shrink-0 text-[12px] text-muted">{r.changes ? `${r.changes} changed` : ""}{r.ahead ? ` ↑${r.ahead}` : ""}</span>}
          onClick={() => nav.push({ s: "git", cwd: r.path })} />
      ))}
    </>
  );
}

// ------------------------------------------------------------------ one repository

export function Git({ cwd }: { cwd: string }) {
  const state = useLoad(() => git<GitState | null>("git_state", { cwd }), [cwd]);
  const s = state.data;
  const online = useApp((a) => a.conn[a.current ?? ""]?.state === "online");
  // back in the app, or connected again: an agent may have gone on
  const reload = state.reload;
  useEffect(() => {
    const onVis = () => { if (!document.hidden) reload(); };
    document.addEventListener("visibilitychange", onVis);
    return () => document.removeEventListener("visibilitychange", onVis);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => { if (online && (s || state.error)) reload(); }, [online]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <Screen title={folderName(s?.root ?? cwd)} sub={s ? s.root : cwd} scroll={false} className="flex flex-col"
      right={<IconBtn label="Refresh" onClick={reload}>{state.loading ? <Spinner className="size-4" /> : <RefreshCw className="size-4" />}</IconBtn>}>
      {s ? <Repo state={s} error={state.error} reload={reload} /> : (
        <div className="min-h-0 flex-1 space-y-2.5 overflow-y-auto p-3">
          {state.error ? <ErrorBox error={state.error} onRetry={reload} /> : s === undefined ? <Loading text="Reading the changes…" /> : <Repos cwd={cwd} />}
        </div>
      )}
    </Screen>
  );
}

function Repo({ state: s, error, reload }: { state: GitState; error: string | null; reload: () => void }) {
  const readonly = useApp((a) => a.machines.find((m) => m.id === a.current)?.access === "readonly");
  const online = useApp((a) => a.conn[a.current ?? ""]?.state === "online");
  /** The ticked files, each as it was then: one that changed since is no longer ticked. */
  const [picked, setPicked] = useKept<Record<string, string>>(`git:${s.root}:picked`, {});
  const [message, setMessage] = useKept(`git:${s.root}:message`, "");
  const [open, setOpen] = useState<string | null>(null);
  const [commits, setCommits] = useState(false);
  const [busy, setBusy] = useState<"commit" | "push" | null>(null);
  /** Asked before a push: also commit first? */
  const [ask, setAsk] = useState<{ commit: boolean } | null>(null);
  const [failed, setFailed] = useState<string | null>(null);

  const can = useMemo(() => s.files.filter((f) => f.kind !== "conflict").map((f) => f.path), [s.files]);
  const seen = useMemo(() => new Map(s.files.map((f) => [f.path, f.seen])), [s.files]);
  const chosen = useMemo(() => can.filter((f) => picked[f] !== undefined && picked[f] === seen.get(f)), [picked, can, seen]);
  const moved = can.filter((f) => picked[f] !== undefined && picked[f] !== seen.get(f));
  const pick = (paths: string[]) => setPicked(Object.fromEntries(paths.map((p) => [p, seen.get(p) ?? ""])));
  const all = can.length > 0 && chosen.length === can.length;
  const tick = (path: string) => setPicked(({ [path]: _, ...rest }) => (chosen.includes(path) ? rest : { ...rest, [path]: seen.get(path) ?? "" }));
  const to = s.push;
  const mayCommit = !readonly && online && !busy && !!s.branch && !s.operation && chosen.length > 0 && !!message.trim();
  const why = !s.branch ? "No branch is checked out, so a commit could get lost. Check out a branch on the computer first."
    : s.operation ? `A ${s.operation} is not finished here. Finish it on the computer first.` : null;

  /** The new commit's hash, or null when there's none (that's known). */
  const commit = async (): Promise<string | null> => {
    setBusy("commit");
    setFailed(null);
    try {
      const sha = await git<string>("git_commit", { cwd: s.root, branch: s.branch, head: s.head, message: message.trim(), files: s.files.filter((f) => chosen.includes(f.path)).map((f) => ({ path: f.path, seen: f.seen })) });
      toast(`Committed ${plural(chosen.length, "file")} · ${sha.slice(0, 7)}`, "ok");
      setMessage("");
      setPicked({});
      setOpen(null);
      return sha;
    } catch (e) {
      setFailed(lost(e, "commit") ?? `Not committed. ${errMsg(e)}`);
      return null;
    } finally {
      setBusy(null);
      reload();
    }
  };
  /** `head`: the newest commit the user agreed to push. */
  const push = async (head: string | null) => {
    if (!to) return;
    setBusy("push");
    setFailed(null);
    try {
      await git<string>("git_push", { cwd: s.root, branch: s.branch, head, remote: to.remote });
      toast(`Pushed to ${to.remote}/${to.branch}`, "ok");
    } catch (e) {
      setFailed(lost(e, "push") ?? `Not pushed. ${pushProblem(e)}`);
    } finally {
      setBusy(null);
      reload();
    }
  };
  const sends = (to?.ahead ?? 0) + (ask?.commit ? 1 : 0);
  const target = to ? `${to.remote}/${to.branch}` : "";

  return (
    <>
      <div className="min-h-0 flex-1 space-y-2.5 overflow-y-auto overscroll-contain p-3">
        {error && <ErrorBox error={error} onRetry={reload} />}
        <div className="rounded-xl border border-line bg-raised px-3 py-2.5">
          <div className="flex items-center gap-2">
            <GitBranch className="size-4 shrink-0 text-accent" />
            <span className="selectable min-w-0 flex-1 font-mono text-[13.5px] font-semibold break-all">{s.branch ?? `No branch (${s.head?.slice(0, 7) ?? "no commits"})`}</span>
          </div>
          <div className="mt-1 text-[12.5px] text-muted">
            {!s.branch ? "A commit is checked out instead of a branch." : !to ? "No remote to push to."
              : to.ahead ? <>{plural(to.ahead, "commit")} to push to <span className="font-mono">{target}</span>{!to.exists && ", a new branch there"}</>
              : to.exists ? <>Nothing to push. <span className="font-mono">{target}</span> has it all.</> : <><span className="font-mono">{target}</span> doesn't exist yet.</>}
          </div>
          {!!to?.behind && <div className="mt-1 text-[12.5px] text-warn">{plural(to.behind, "commit")} on {target} {to.behind === 1 ? "is" : "are"} not here yet. Pull on the computer before you push.</div>}
          {!!to?.commits.length && (
            <button aria-expanded={commits} onClick={() => setCommits(!commits)} className="mt-1 flex min-h-9 items-center gap-1 text-[12.5px] font-semibold text-accent">
              <ChevronRight className={clsx("size-4 transition", commits && "rotate-90")} />{commits ? "Hide the commits" : "Show the commits"}
            </button>
          )}
          {commits && to?.commits.map((c) => <div key={c.short} className="flex gap-2 py-0.5 text-[12.5px]"><span className="shrink-0 font-mono text-faint">{c.short}</span><span className="min-w-0 break-words">{c.subject}</span></div>)}
          {!readonly && to && s.branch && (to.ahead > 0 || !to.exists) && s.head && (
            <Btn block className="mt-2" loading={busy === "push"} disabled={!online || !!busy} onClick={() => setAsk({ commit: false })}><CloudUpload className="size-4" />{to.ahead ? `Push ${plural(to.ahead, "commit")}` : "Push the branch"}</Btn>
          )}
        </div>
        {why && <div className="flex items-start gap-2 rounded-xl bg-warn/15 px-3 py-2.5 text-[13px] text-warn"><TriangleAlert className="mt-0.5 size-4 shrink-0" />{why}</div>}

        <Section right={!readonly && can.length > 1 && <button className="min-h-9 pl-2 text-[12.5px] font-semibold tracking-normal text-accent normal-case" onClick={() => pick(all ? [] : can)}>{all ? "Select none" : "Select all"}</button>}>
          {s.total ? plural(s.total, "changed file") : "Changes"}
        </Section>
        {s.total === 0 && <Empty icon={<Check className="size-8" />} title="No changes">Everything is committed.</Empty>}
        {s.files.map((f) => (
          <File key={f.path} f={f} root={s.root} at={s} open={open === f.path} onOpen={() => setOpen(open === f.path ? null : f.path)}
            ticked={chosen.includes(f.path)} onTick={readonly ? undefined : () => tick(f.path)} />
        ))}
        {s.total > s.files.length && <Note>The first {s.files.length} of {s.total} files. Commit the rest on the computer.</Note>}
        {readonly && s.total > 0 && <Note>This phone has read-only access: it can look, but not commit or push.</Note>}
      </div>
      {failed && <div className="max-h-[30vh] shrink-0 overflow-y-auto px-3 pb-2"><ErrorBox error={failed} /></div>}
      {!readonly && s.total > 0 && !why && (
        <div className="shrink-0 space-y-2 border-t border-line bg-panel p-3">
          <TextArea aria-label="Commit message" rows={2} className="max-h-40 min-h-11 resize-none" placeholder="What did you change?" value={message} onChange={(e) => setMessage(e.target.value)} />
          <div className="flex gap-2">
            <Btn className="flex-1" loading={busy === "commit"} disabled={!mayCommit} onClick={() => void commit()}><GitCommitHorizontal className="size-4" />Commit{chosen.length > 0 && ` ${plural(chosen.length, "file")}`}</Btn>
            {to && <Btn className="flex-1" variant="primary" disabled={!mayCommit} onClick={() => setAsk({ commit: true })}><CloudUpload className="size-4" />Commit & push</Btn>}
          </div>
          {moved.length > 0 && <div className="text-center text-[12px] text-warn">{moved.length === 1 ? `${moved[0]} changed` : `${moved.length} files changed`} after you ticked {moved.length === 1 ? "it" : "them"}. Look again and tick again.</div>}
          {!(chosen.length && message.trim()) && <div className="text-center text-[12px] text-muted">{chosen.length ? "Write a message for the commit." : "Tick the files to commit."}</div>}
        </div>
      )}
      <Confirm open={!!ask} danger={!!s.branch && SHARED.test(s.branch)} title={ask?.commit ? "Commit and push?" : "Push?"} confirm={ask?.commit ? "Commit & push" : "Push"} onCancel={() => setAsk(null)}
        onConfirm={() => { const a = ask; setAsk(null); void (async () => { const head = a?.commit ? await commit() : s.head; if (head) await push(head); })(); }}>
        {sends ? <>{plural(sends, "commit")} {sends === 1 ? "goes" : "go"} to <b className="font-mono break-all">{target}</b></> : <>The branch goes to <b className="font-mono break-all">{target}</b></>}{to && !to.exists && ", a new branch there"}.
        {s.branch && SHARED.test(s.branch) && <> Others may build from <b>{s.branch}</b>.</>}
      </Confirm>
    </>
  );
}

function File({ f, root, at, open, onOpen, ticked, onTick }: { f: Changed; root: string; /** The state it's from: a new one reads the diff again. */ at: GitState; open: boolean; onOpen: () => void; ticked: boolean; onTick?: () => void }) {
  const name = f.path.split("/").pop() ?? f.path;
  const dir = f.path.slice(0, -name.length - 1);
  const [letter, tone] = KIND[f.kind];
  return (
    <div className="rounded-xl bg-raised">
      <div className="flex items-stretch">
        {onTick && (
          <button role="checkbox" aria-checked={ticked} aria-label={`Commit ${f.path}`} disabled={f.kind === "conflict"} onClick={onTick} className="flex w-12 shrink-0 items-center justify-center disabled:opacity-40">
            <span className={clsx("flex size-6 items-center justify-center rounded-md border-2", ticked ? "border-accent bg-accent text-accent-fg" : "border-faint")}>{ticked && <Check className="size-4" />}</span>
          </button>
        )}
        <button aria-expanded={open} onClick={onOpen} className={clsx("flex min-h-13 min-w-0 flex-1 items-center gap-2 py-2 pr-3 text-left", !onTick && "pl-3")}>
          <span className="min-w-0 flex-1">
            <span className="block truncate font-semibold">{name}</span>
            <span className="block truncate text-[11.5px] text-muted">{f.kind === "conflict" ? "has conflicts" : f.oldPath ? `was ${f.oldPath}` : dir || "top folder"}</span>
          </span>
          {f.additions !== null && f.deletions !== null && <span className="shrink-0 font-mono text-[11px]"><span className="text-ok">+{f.additions}</span> <span className="text-danger">−{f.deletions}</span></span>}
          <span aria-label={f.kind} className={clsx("w-4 shrink-0 text-center font-mono text-[12px] font-bold", tone)}>{letter}</span>
          <ChevronRight className={clsx("size-4 shrink-0 text-faint transition", open && "rotate-90")} />
        </button>
      </div>
      {open && <FileDiff f={f} root={root} at={at} />}
    </div>
  );
}

/** Rows drawn at first, and with each "Show more". */
const ROWS = 400;

function FileDiff({ f, root, at }: { f: Changed; root: string; at: GitState }) {
  const diff = useLoad(() => git<{ text: string; cut: boolean }>("git_file_diff", { cwd: root, path: f.path }), [root, f.path, at]);
  const rows = useMemo(() => diffRows(diff.data?.text ?? ""), [diff.data]);
  const [max, setMax] = useState(ROWS);
  return (
    <div className="flex flex-col gap-1.5 px-2 pb-2">
      {f.kind !== "deleted" && <FileLink path={f.path} cwd={root} />}
      {diff.error ? <ErrorBox error={diff.error} onRetry={diff.reload} /> : !diff.data ? <Loading text="Reading the diff…" /> : (
        <div className="selectable overflow-hidden rounded-lg border border-line bg-panel py-1 font-mono text-[11.5px] leading-relaxed">
          {rows.length === 0 && <div className="px-2 text-muted">{diff.data.cut ? "This file is too large to show here." : f.kind === "renamed" ? "Only the name changed." : "No lines to show."}</div>}
          {rows.slice(0, max).map((r, n) => r.kind === "hunk" ? <div key={n} className={clsx("truncate bg-hover px-2 text-faint", n > 0 && "mt-1")}>⋯ {r.text}</div>
            : r.kind === "note" ? <div key={n} className="px-2 text-faint italic">{r.text}</div> : (
              <div key={n} className={clsx("flex pr-2", r.kind === "add" ? "bg-ok/10" : r.kind === "del" && "bg-danger/10")}>
                <span className="w-9 shrink-0 pr-1 text-right text-faint select-none">{r.line}</span>
                <span className={clsx("w-3.5 shrink-0 select-none", r.kind === "add" ? "text-ok" : "text-danger")}>{r.kind === "add" ? "+" : r.kind === "del" ? "−" : ""}</span>
                <span className="min-w-0 flex-1 break-all whitespace-pre-wrap">{r.text || " "}</span>
              </div>
            ))}
          {rows.length > max && <button onClick={() => setMax(max + 4 * ROWS)} className="min-h-11 w-full text-center font-sans text-[13px] font-semibold text-accent">Show more ({rows.length - max} lines)</button>}
          {rows.length > 0 && rows.length <= max && diff.data.cut && <div className="px-2 text-faint italic">The diff is longer. See the rest on the computer.</div>}
        </div>
      )}
    </div>
  );
}
