// Settings → GitHub images: the private repositories with "Always upload to this repository" on
// (src-tauri/src/github_images/always.rs).
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { Button, Dialog, Input } from "../../components/ui";
import { api, errMsg } from "../../lib/api";
import type { GithubImageAlways } from "../../lib/types";

const useOpen = create(() => ({ open: false }));
export const openAlwaysUpload = () => useOpen.setState({ open: true });

export function AlwaysUploadDialog() {
  const open = useOpen((s) => s.open);
  const [list, setList] = useState<GithubImageAlways[] | null>(null);
  const [repo, setRepo] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!open) return;
    setList(null);
    setRepo("");
    api.githubImageAlways().then(setList).catch((e) => toast.error("Could not read the setting", { description: errMsg(e) }));
    // (the upload dialog or another window changes it too)
    const off = listen<GithubImageAlways[]>("github-image-always", (e) => setList(e.payload));
    return () => void off.then((f) => f()).catch(() => {});
  }, [open]);
  const ready = /^[\w.-]+\/[\w.-]+$/.test(repo.trim()) && !busy;
  const turnOn = async () => {
    if (!ready) return;
    setBusy(true);
    try {
      setList(await api.githubImageAlwaysOn(repo.trim()));
      setRepo("");
    } catch (e) {
      toast.error("Not turned on", { description: errMsg(e) });
    } finally {
      setBusy(false);
    }
  };
  const turnOff = (r: GithubImageAlways) => {
    api.githubImageAlwaysOff(r.host, r.repo).then(setList).catch((e) => toast.error("Could not turn it off", { description: errMsg(e) }));
  };
  return (
    <Dialog open={open} onClose={() => useOpen.setState({ open: false })} title="GitHub images" width={460} dirty={false}>
      {list && (
        <div className="grid gap-2.5 text-[12.5px]">
          <p className="text-muted">
            DevCat asks you before an image goes to GitHub. For the private repositories here it doesn't: images go up
            before anyone looks at them, so names or client data in a screenshot become visible to everyone who can see
            the repository. DevCat then shows you what went up. It still asks for an agent that works in another
            folder.
          </p>
          {list.length > 0 ? (
            <ul className="divide-y divide-line rounded-md border border-line">
              {list.map((r) => (
                <li key={`${r.host}/${r.repo}`} className="flex items-center gap-2 px-2.5 py-1.5">
                  <span className="selectable min-w-0 flex-1 break-all font-mono">{r.repo}</span>
                  {r.host !== "github.com" && <span className="text-muted">{r.host}</span>}
                  <Button size="sm" onClick={() => turnOff(r)}>Turn off</Button>
                </li>
              ))}
            </ul>
          ) : <p>No repository: DevCat asks about every image.</p>}
          <div className="flex gap-2">
            <Input
              className="flex-1"
              aria-label="Repository (owner/name)"
              placeholder="owner/name"
              value={repo}
              onChange={(e) => setRepo(e.target.value)}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) void turnOn(); }}
            />
            <Button loading={busy} disabled={!ready} onClick={() => void turnOn()}>Always upload</Button>
          </div>
          <p className="text-muted">DevCat checks on GitHub that it's private, now and at every upload. If it no longer is, DevCat asks again.</p>
        </div>
      )}
    </Dialog>
  );
}
