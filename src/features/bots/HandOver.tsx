// "Hand over to a bot": a chat the user has with any agent goes to one of their bots, which goes on from
// there. DevCat gives the bot the chat's text (without secrets), its folder and its branch.
import { Bot as BotIcon } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import { Button, Dialog, Field, Select, Spinner, Textarea } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { useConnections } from "../../store/connections";
import { useComputers } from "../computers/store";
import type { Bot } from "./api";
import { botsApi } from "./api";
import { HAND_MAX, canHandOver, chatTitle } from "./logic";
import { loadState, openBot, openTeam, useBots, type Handing } from "./store";

export function HandOver() {
  const h = useBots((s) => s.handing);
  return h ? <Ask h={h} /> : null;
}

const close = () => useBots.setState({ handing: null });
const inside = (folder: string, f: string) => folder === f || folder.startsWith(f.replace(/[\\/]+$/, "") + (f.includes("\\") ? "\\" : "/"));

function Ask({ h }: { h: Handing }) {
  const states = useBots((s) => s.states);
  const computers = useComputers((s) => s.computers);
  const projects = useConnections((s) => s.projects);
  const focus = useConnections((s) => s.focusProjectId);
  const [chat, setChat] = useState<Awaited<ReturnType<Handing["load"]>> | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [task, setTask] = useState("");
  const [picked, setPicked] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let live = true;
    void loadState();
    h.load().then((c) => { if (live) setChat(c); }, (e) => { if (live) setError(errMsg(e)); });
    return () => { live = false; };
  }, [h]);

  const folder = chat?.folder ?? h.folder;
  const where = (c: string) => computers.find((x) => x.id === c)?.name ?? "another computer";
  // the folder's project first, its Admin before the others: it knows who fits
  const list = useMemo(() => {
    const ids = projects.filter((p) => p.folders?.some((f) => inside(folder, f))).map((p) => p.name.toLowerCase());
    const mine = ids.length ? ids : projects.filter((p) => p.id === focus).map((p) => p.name.toLowerCase());
    return Object.entries(states)
      .flatMap(([c, s]) => s.bots.map((bot) => ({ key: `${c}/${bot.id}`, computer: c, bot, own: mine.includes(bot.project.toLowerCase()), old: !!c && !canHandOver(s.version) })))
      .sort((a, b) => Number(b.own) - Number(a.own) || a.bot.project.localeCompare(b.bot.project) || Number(!!a.computer) - Number(!!b.computer) || Number(b.bot.admin) - Number(a.bot.admin) || a.bot.name.localeCompare(b.bot.name));
  }, [states, projects, focus, folder]);
  const can = (x: (typeof list)[0]) => x.bot.status !== "elsewhere" && !x.old;
  const to = list.find((x) => x.key === picked) ?? list.find(can);
  const label = (b: Bot, c: string, old: boolean) => `${b.admin ? "Admin (gives it to the right bot)" : b.name}${c ? ` · on ${where(c)}` : ""}${old ? " (update DevCat there first)" : b.status === "elsewhere" ? " (runs in its old program)" : b.paused ? " (off)" : ""}`;
  const groups = [...new Set(list.map((x) => x.bot.project))];

  const send = async () => {
    if (!chat || !to) return;
    setBusy(true);
    try {
      const title = chatTitle(chat.markdown) || h.title;
      await botsApi.handOver(to.computer || null, to.bot.id, {
        task: task.trim(), agent: chat.agent ?? h.agent, title, folder, branch: h.branch,
        elsewhere: to.computer === h.computer ? "" : h.computer ? h.computerName : "the one the user works at", conversation: chat.markdown.slice(-HAND_MAX),
      });
      toast.success(`${to.bot.name} has it`, { action: { label: "Open its chat", onClick: () => openBot(to.bot, to.computer || null) } });
      void loadState(to.computer || null);
      close();
    } catch (e) {
      toast.error(errMsg(e));
    }
    setBusy(false);
  };
  return (
    <Dialog open onClose={close} title="Hand over to a bot" width={520} dirty={!!task.trim()} footer={<><Button onClick={close}>Cancel</Button><Button variant="primary" disabled={!chat || !to || !can(to)} loading={busy} onClick={() => void send()}>Hand over</Button></>}>
      <div className="flex flex-col gap-3">
        <div className="flex items-center gap-2 rounded-md border border-line bg-panel px-3 py-2 text-xs text-muted">
          {error ? <span className="selectable text-danger">{error}</span> : !chat ? <><Spinner className="size-3.5" />Reading the chat…</> : (
            <span className="min-w-0"><span className="block truncate text-[13px] text-fg">{chatTitle(chat.markdown) || h.title || "This chat"}</span>{chat.agent ?? h.agent} · {chat.messages} message{chat.messages === 1 ? "" : "s"}{h.branch ? ` · ${h.branch}` : ""}{h.computer ? ` · on ${h.computerName}` : ""}</span>
          )}
        </div>
        {list.length === 0 ? (
          <div className="flex flex-col items-start gap-2 text-[13px] text-muted">You have no bots yet.<Button onClick={() => { close(); openTeam(); }}><BotIcon className="size-3.5" />Make your first bot</Button></div>
        ) : (
          <>
            <Field label="To">
              <Select value={to?.key ?? ""} onChange={(e) => setPicked(e.target.value)}>
                {groups.map((g) => <optgroup key={g} label={g}>{list.filter((x) => x.bot.project === g).map((x) => <option key={x.key} value={x.key} disabled={!can(x)}>{label(x.bot, x.computer, x.old)}</option>)}</optgroup>)}
              </Select>
            </Field>
            <Field label="What should it do?" hint="Leave it empty and the bot goes on from where the chat stops.">
              <Textarea rows={3} autoFocus value={task} onChange={(e) => setTask(e.target.value)} placeholder="Finish it, run the tests and open a pull request" onKeyDown={(e) => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void send(); }} />
            </Field>
            <p className="text-xs text-faint">The bot gets the chat's text, without tool output and with secrets hidden.{to && to.computer !== h.computer ? " It works on another computer: push your changes first, or it won't have them." : " It works on the files as they are now: stop this chat first if it still changes them."}</p>
          </>
        )}
      </div>
    </Dialog>
  );
}
