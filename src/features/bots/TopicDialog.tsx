// Setting a topic up: its name, what it's about and which bots are in it, here and on the other
// computers. The Admin is in every topic, and makes one too when it's asked to.
import { useState } from "react";
import { Button, Checkbox, Dialog, Input, Textarea } from "../../components/ui";
import { useComputers } from "../computers/store";
import { confirmDialog } from "../connections/dialogs";
import { pickable, type Room, type RoomMember } from "./logic";
import { deleteTopics, openRoom, saveTopic, useBots } from "./store";

const keyOf = (m: RoomMember) => `${m.where}/${m.name.toLowerCase()}`;

/** `room`: the one to change; none makes a new one in `project` (by name) and opens it. */
export function TopicDialog({ project, room, onClose }: { project: string; room?: Room; onClose: () => void }) {
  const states = useBots((s) => s.states);
  const computers = useComputers((s) => s.computers);
  const [name, setName] = useState(room?.name ?? "");
  const [about, setAbout] = useState(room?.about ?? "");
  const all = pickable(states, project, (c) => computers.find((x) => x.id === c)?.name ?? "another computer");
  // (a bot in it that isn't known now, like one of a computer that is off, stays in it)
  for (const m of room?.members ?? []) if (!m.admin && !all.some((a) => keyOf(a) === keyOf(m))) all.push(m);
  const [picked, setPicked] = useState(() => new Set(room?.members.filter((m) => !m.admin).map(keyOf)));
  const [busy, setBusy] = useState(false);
  const members = all.filter((m) => picked.has(keyOf(m)));
  const ready = !!name.trim() && members.length > 0 && !busy;
  const save = async () => {
    if (!ready) return;
    setBusy(true);
    const r = await saveTopic(room ?? null, { project, name: name.trim(), about: about.trim(), members });
    setBusy(false);
    if (!r) return;
    onClose();
    if (!room) openRoom(r);
  };
  return (
    <Dialog open onClose={onClose} title={room ? "Topic" : `New topic in ${project}`} width={460} footer={<><Button onClick={onClose}>Cancel</Button><Button variant="primary" loading={busy} disabled={!ready} onClick={() => void save()}>{room ? "Save" : "Make the topic"}</Button></>}>
      <div className="flex flex-col gap-3">
        <label className="flex flex-col gap-1 text-xs text-muted">Name<Input autoFocus value={name} maxLength={60} placeholder="Checkout" onChange={(e) => setName(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) void save(); }} /></label>
        <label className="flex flex-col gap-1 text-xs text-muted">What it's about (your bots read this)<Textarea rows={2} className="!font-sans !text-[13px]" maxLength={600} value={about} placeholder="Everything about paying: the cart, discounts, invoices" onChange={(e) => setAbout(e.target.value)} /></label>
        <div className="flex flex-col gap-1.5">
          <span className="text-xs text-muted">Bots in it</span>
          <div className="flex max-h-56 flex-col gap-1.5 overflow-y-auto">
            {all.map((m) => <Checkbox key={keyOf(m)} label={m.where ? `${m.name} (on ${m.where})` : m.name} checked={picked.has(keyOf(m))} onChange={(on) => setPicked((x) => { const n = new Set(x); if (on) n.add(keyOf(m)); else n.delete(keyOf(m)); return n; })} />)}
            {all.length === 0 && <span className="text-xs text-faint">{project} has no bots yet. Tell the Admin which ones you need.</span>}
          </div>
          <span className="text-[11px] text-faint">The Admin is in every topic. They write to each other and to you in its group chat.</span>
        </div>
      </div>
    </Dialog>
  );
}

/** Delete topics after a question. Whether they are gone. */
export async function askDelete(list: Room[]): Promise<boolean> {
  const ok = await confirmDialog({ title: list.length === 1 ? `Delete ${list[0].name}` : `Delete ${list.length} topics`, message: `The group chat${list.length === 1 ? "" : "s"} go${list.length === 1 ? "es" : ""}. What was said stays in each bot's own chat, and work that goes on isn't stopped.`, confirmLabel: "Delete", danger: true });
  return ok ? deleteTopics(list) : false;
}
