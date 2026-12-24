// What went up to GitHub without a question ("Always upload to this repository"): a message with the
// picture and a way to take it off the branch again.
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { Button } from "../../components/ui";
import { api, errMsg } from "../../lib/api";
import type { GithubImageUploaded } from "../../lib/types";

const SHOW_MS = 30_000;

export function showUploaded(u: GithubImageUploaded, duration = SHOW_MS) {
  toast("Image uploaded to GitHub", { id: u.id, duration, description: <Uploaded u={u} /> });
}

function Uploaded({ u }: { u: GithubImageUploaded }) {
  const [picture, setPicture] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => { api.githubImagePicture(u.id).then(setPicture, () => {}); }, [u.id]);
  const remove = async () => {
    setBusy(true);
    setError(null);
    // (it stays until GitHub answered, and after a failure)
    showUploaded(u, Infinity);
    try {
      // the message goes in every window ("github-image-removed")
      await api.githubImageRemove(u.id);
      toast.success("Image removed", { description: `It's off the branch in ${u.repo}, but stays in the branch's history.` });
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="mt-1 space-y-1.5">
      <div className="flex items-start gap-2.5">
        {picture && <img src={picture} alt="" className="max-h-16 max-w-24 shrink-0 rounded border border-line object-contain" />}
        <div className="min-w-0 break-words">
          {u.by === "You" ? "By you" : <>By <b>{u.by}</b></>}, to <span className="font-mono">{u.repo}</span>{u.number != null && <>, for <b>#{u.number}</b></>}.
          {" "}{u.existed ? "The same image was there already." : "Remove takes it off the branch, not out of its history."}
        </div>
      </div>
      {error && <p className="break-words text-danger">{error}</p>}
      {!u.existed && <Button size="sm" loading={busy} onClick={() => void remove()}>Remove</Button>}
    </div>
  );
}
