// A topic's group chat: what its bots and the user say to each other, in one place, with the bots'
// cards to answer. It's made of their own chats (`talk`), so nothing is said twice; the same topic on
// several computers is one.
import { ArrowDown, Pencil, Trash2, Users } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button, IconButton, Spinner } from "../../components/ui";
import type { Tab } from "../../tabs/types";
import { useTabs } from "../../store/tabs";
import { useComputers } from "../computers/store";
import { Composer, Entry, Live, OnTheWay, day, dayLabel } from "./Chat";
import { Details } from "./Details";
import { useFollow } from "./follow";
import { onTheWay, rooms as roomsOf, talk, type Room } from "./logic";
import type { Placed } from "./MapView";
import { TopicDialog, askDelete } from "./TopicDialog";
import { chatKey, leaveRoom, loadRoom, useBots } from "./store";

/** The topics of all computers, as the window shows them. */
export function useRooms(): Room[] {
  const states = useBots((s) => s.states);
  const computers = useComputers((s) => s.computers);
  return useMemo(() => roomsOf(states, (c) => computers.find((x) => x.id === c)?.name ?? "another computer"), [states, computers]);
}

export function TopicView({ tab, topic }: { tab: Tab; topic: { computer: string; id: string } }) {
  const states = useBots((s) => s.states);
  const loaded = useBots((s) => s.rooms);
  const room = useRooms().find((r) => r.parts.some((p) => p.computer === topic.computer && p.id === topic.id));
  const [details, setDetails] = useState<{ job: string; computer: string; bot: string } | null>(null);
  const [editing, setEditing] = useState(false);
  const parts = room?.parts.map((p) => chatKey(p.computer, p.id)).join() ?? "";
  useEffect(() => {
    const list = room?.parts ?? [];
    list.forEach((p) => void loadRoom(p.computer || null, p.id));
    return () => list.forEach((p) => leaveRoom(p.computer || null, p.id));
  }, [parts]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (room && tab.title !== room.name) useTabs.getState().update(tab.id, { title: room.name }); }, [room?.name]); // eslint-disable-line react-hooks/exhaustive-deps
  const have = room?.parts.map((p) => ({ computer: p.computer, page: loaded[chatKey(p.computer, p.id)] })) ?? [];
  const items = useMemo(() => talk(have.filter((h) => h.page).map((h) => ({ computer: h.computer, ...h.page! }))), have.map((h) => h.page)); // eslint-disable-line react-hooks/exhaustive-deps
  const botOf = (computer: string, id: string) => states[computer]?.bots.find((b) => b.id === id);
  const working: Placed[] = (room?.members ?? []).flatMap((m) => { const b = m.id ? botOf(m.computer, m.id) : undefined; return b?.job && room!.jobs.includes(`${m.computer}/${b.job}`) ? [{ bot: b, computer: m.computer || null, where: m.where }] : []; });
  const sent = useBots((s) => s.sending[room?.key ?? ""]);
  const sending = onTheWay(items.map((x) => x.item), sent ?? []);
  const { scroller, inner, up, toEnd, hold, onScroll } = useFollow([items.length, items[items.length - 1]?.item.state, working.length, sending.length]);

  if (!states[topic.computer]) return <div className="flex h-full items-center justify-center text-muted"><Spinner /></div>;
  if (!room) return <div className="flex h-full items-center justify-center text-muted">This topic isn't there any more.</div>;
  const team: Placed[] = room.members.flatMap((m) => { const b = m.id ? botOf(m.computer, m.id) : undefined; return b ? [{ bot: b, computer: m.computer || null, where: m.where }] : []; });
  const problem = have.find((h) => h.page?.error && !h.page.items.length)?.page?.error;
  // what hides the earliest entries is the part with the latest start
  const more = have.filter((h) => h.page?.more).sort((a, b) => (b.page!.items[0]?.item.at ?? 0) - (a.page!.items[0]?.item.at ?? 0))[0];
  const earlier = () => {
    const part = room.parts.find((p) => p.computer === more?.computer);
    const el = scroller.current;
    if (!part || !el) return;
    const from = el.scrollHeight - el.scrollTop;
    hold();
    void loadRoom(part.computer || null, part.id, true).then(() => requestAnimationFrame(() => { el.scrollTop = el.scrollHeight - from; }));
  };
  const opened = details && botOf(details.computer, details.bot);
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="group flex h-10 shrink-0 items-center gap-2.5 border-b border-line px-4">
        <Users className="size-4 shrink-0 text-accent" />
        <span className="max-w-[40%] shrink-0 truncate font-semibold" title={room.name}>{room.name}</span>
        <span className="min-w-0 flex-1 truncate text-xs text-muted" title={room.about || undefined}>{room.members.map((m) => (m.where ? `${m.name} (on ${m.where})` : m.name)).join(", ")} · {room.project}</span>
        <IconButton title={room.made ? "Name, purpose and bots" : "Keep it as a topic: give it a name and its bots"} onClick={() => setEditing(true)}><Pencil className="size-4" /></IconButton>
        <IconButton title="Delete this topic" onClick={() => void askDelete([room]).then((ok) => { if (ok) useTabs.getState().close(tab.id); })}><Trash2 className="size-4" /></IconButton>
      </div>
      <div className="flex min-h-0 flex-1">
        <div className="relative flex min-w-0 flex-1 flex-col">
          <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto px-4" onScroll={onScroll}>
            <div ref={inner} className="mx-auto flex max-w-[740px] flex-col gap-3 py-5">
              {more && <Button size="sm" variant="ghost" className="self-center" onClick={earlier}>Earlier messages</Button>}
              {problem ? <div className="selectable self-center text-center text-xs text-danger">{problem}</div> : have.some((h) => !h.page) ? <Spinner className="self-center" /> : items.length === 0 && <div className="self-center py-10 text-center text-xs text-faint">{room.about && <p className="mb-2 text-muted">{room.about}</p>}Write to one of the bots, or to all. What they say to each other about this shows here too.</div>}
              {items.map((x, n) => {
                const bot = botOf(x.computer, x.bot);
                const prev = items[n - 1];
                return bot && (
                  <div key={x.item.id} className="flex flex-col gap-3">
                    {(!prev || day(prev.item.at) !== day(x.item.at)) && <div className="self-center text-[11px] text-faint">{dayLabel(x.item.at)}</div>}
                    <Entry group to={x.got && x.got.length > 1 ? x.got.map((g) => botOf(g.computer, g.bot)?.name ?? "").filter(Boolean).join(", ") : undefined} item={x.item} bot={bot} computer={x.computer || null} onDetails={(job) => setDetails({ job, computer: x.computer, bot: x.bot })}
                      first={!prev || prev.item.kind === "task" || prev.item.from.name !== x.item.from.name} last={!!x.item.job && x.item.job !== bot.job && !items.slice(n + 1).some((y) => y.item.job === x.item.job && y.bot === x.bot)} />
                  </div>
                );
              })}
              {working.map((p) => <Live key={chatKey(p.computer, p.bot.id)} named bot={p.bot} computer={p.computer} onDetails={(job) => setDetails({ job, computer: p.computer ?? "", bot: p.bot.id })} />)}
              <OnTheWay list={sending} />
            </div>
          </div>
          {up && <button title="To the newest message" className="absolute bottom-36 left-1/2 flex size-7 -translate-x-1/2 items-center justify-center rounded-full border border-line bg-raised text-muted shadow-lg hover:text-fg" onClick={toEnd}><ArrowDown className="size-4" /></button>}
          {team[0] && <Composer key={room.key} bot={team[0].bot} computer={team[0].computer} team={team.slice(1)} starters={[]} room={room} last={items[items.length - 1]?.item.id ?? null} />}
        </div>
        {opened && <div className="w-[44%] min-w-80 shrink-0"><Details key={details.job} job={details.job} bot={opened} computer={details.computer || null} onClose={() => setDetails(null)} /></div>}
      </div>
      {editing && <TopicDialog project={room.project} room={room} onClose={() => setEditing(false)} />}
    </div>
  );
}
