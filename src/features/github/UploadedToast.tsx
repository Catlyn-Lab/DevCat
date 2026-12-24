// What went up to GitHub without a question ("Always upload to this repository"): one message that
// lists every upload the user hasn't closed yet, newest first, each with its picture and a way to
// take it off the branch again. It stays until they close it, which closes it in every window.
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { Button } from "../../components/ui";
import { api, errMsg } from "../../lib/api";
import type { GithubImageUploaded } from "../../lib/types";

const ID = "github-uploaded";
type Row = GithubImageUploaded & { busy?: boolean; error?: string };
/** Newest first. */
let rows: Row[] = [];
/** Closed or removed: a list fetched just before doesn't bring one back. */
const gone = new Set<string>();
const isNew = (u: GithubImageUploaded) => !gone.has(u.id) && !rows.some((r) => r.id === u.id);

function show() {
  if (!rows.length) {
    toast.dismiss(ID);
    return;
  }
  // (a new element each time: the toaster measures the message again)
  toast(rows.length === 1 ? "Image uploaded to GitHub" : `${rows.length} images uploaded to GitHub`, {
    id: ID,
    duration: Infinity,
    // only its own button closes it: whatever else clears the messages (the tour) isn't the user seeing it
    closeButton: false,
    dismissible: false,
    onDismiss: () => { if (rows.length) setTimeout(show, 500); },
    description: <Uploads list={rows} />,
  });
}

/** One that just went up. */
export function uploaded(u: GithubImageUploaded) {
  if (!isNew(u)) return;
  rows = [u, ...rows];
  show();
}

/** The ones a window that just opened asks for, newest first (what came in meanwhile is newer). */
export function uploadedBefore(list: GithubImageUploaded[]) {
  const older = list.filter(isNew);
  if (!older.length) return;
  rows = [...rows, ...older];
  show();
}

/** Closed or removed, here or in another window. */
export function uploadsGone(ids: string[]) {
  ids.forEach((id) => gone.add(id));
  const left = rows.filter((r) => !gone.has(r.id));
  if (left.length === rows.length) return;
  rows = left;
  show();
}

function change(id: string, p: Partial<Row>) {
  rows = rows.map((r) => (r.id === id ? { ...r, ...p } : r));
  show();
}

function close(list: Row[]) {
  const ids = list.map((r) => r.id);
  uploadsGone(ids);
  api.githubImageSeen(ids).catch(() => {});
}

async function remove(u: Row) {
  change(u.id, { busy: true, error: undefined });
  try {
    await api.githubImageRemove(u.id);
    uploadsGone([u.id]);
    toast.success("Image removed", { description: `It's off the branch in ${u.repo}, but stays in the branch's history.` });
  } catch (e) {
    // (the list was closed meanwhile: it can't say so)
    if (gone.has(u.id)) toast.error(errMsg(e));
    else change(u.id, { busy: false, error: errMsg(e) });
  }
}

function Uploads({ list }: { list: Row[] }) {
  return (
    <div className="mt-1">
      <ul className="max-h-[min(50vh,380px)] divide-y divide-line overflow-y-auto">
        {list.map((u) => <Upload key={u.id} u={u} />)}
      </ul>
      <div className="mt-2 flex items-center justify-between gap-2">
        <span className="text-muted">Remove takes one off the branch, not out of its history.</span>
        <Button size="sm" onClick={() => close(list)}>Close</Button>
      </div>
    </div>
  );
}

function Upload({ u }: { u: Row }) {
  const [picture, setPicture] = useState<string | null>(null);
  useEffect(() => { api.githubImagePicture(u.id).then(setPicture, () => {}); }, [u.id]);
  return (
    <li className="flex items-start gap-2.5 py-1.5">
      <div className="flex h-12 w-20 shrink-0 items-center justify-center overflow-hidden rounded border border-line">
        {picture && <img src={picture} alt="" className="max-h-full max-w-full object-contain" />}
      </div>
      <div className="min-w-0 flex-1 break-words">
        {u.by === "You" ? "By you" : <>By <b>{u.by}</b></>}, to <span className="font-mono">{u.repo}</span>{u.number != null && <>, for <b>#{u.number}</b></>}.
        {u.existed && " The same image was there already."}
        {u.error && <p className="text-danger">{u.error}</p>}
      </div>
      {!u.existed && <Button size="sm" loading={u.busy} onClick={() => void remove(u)}>Remove</Button>}
    </li>
  );
}
