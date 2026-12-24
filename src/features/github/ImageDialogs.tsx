// Pictures for GitHub issues and pull requests (src-tauri/src/github_images.rs): the question
// before an upload, an agent's or the user's own (the picture, the repository, who can see it), what
// went up without one ("Always upload to this repository": UploadedToast.tsx), and "Copy as GitHub
// image link…" of the image viewer and the Review tab. Both are mounted once, in AppShell.
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { ImageUp } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { Badge, Button, Checkbox, Dialog, Field, Input } from "../../components/ui";
import { api, errMsg } from "../../lib/api";
import { writeClipboard } from "../../lib/terminalKeys";
import type { GithubImageAsk, GithubImageSource, GithubImageUploaded } from "../../lib/types";
import { IS_MAIN_WINDOW } from "../../lib/windows";
import { FRESH_MS, leftOver, settled } from "../agent/keys";
import { fmtSize } from "../files/format";
import { uploaded, uploadedBefore, uploadsGone } from "./UploadedToast";

const useAsks = create<{ asks: GithubImageAsk[] }>(() => ({ asks: [] }));
const without = (id: string) => useAsks.setState((s) => ({ asks: s.asks.filter((a) => a.id !== id) }));

/** Someone wants to upload a picture: show exactly what goes where, and upload only on this user's yes. */
export function GithubImagePrompt() {
  const asks = useAsks((s) => s.asks);
  const ask = asks[0];
  useEffect(() => {
    const add = (a: GithubImageAsk) => useAsks.setState((s) => ({ asks: [...s.asks.filter((x) => x.id !== a.id), a] }));
    const offs = [
      listen<GithubImageAsk>("github-image-confirm", (e) => {
        add(e.payload);
        if (IS_MAIN_WINDOW && !document.hasFocus()) void getCurrentWindow().requestUserAttention(UserAttentionType.Critical).catch(() => {});
      }),
      listen<{ id: string }>("github-image-resolved", (e) => without(e.payload.id)),
      listen<GithubImageUploaded>("github-image-uploaded", (e) => uploaded(e.payload)),
      // (removed, or the list closed, in this window or another)
      listen<{ id: string }>("github-image-removed", (e) => uploadsGone([e.payload.id])),
      listen<{ ids: string[] }>("github-image-seen", (e) => uploadsGone(e.payload.ids)),
    ];
    // (a window that opens or reloads later)
    void Promise.all(offs).then(() => {
      api.githubImagePending().then((l) => l.forEach(add)).catch(() => {});
      api.githubImageUploads().then(uploadedBefore).catch(() => {});
    }).catch(() => {});
    return () => offs.forEach((off) => void off.then((f) => f()).catch(() => {}));
  }, []);
  // a new question is a new dialog: nothing of the last one (its picture) stays
  return ask ? <Prompt key={ask.id} ask={ask} more={asks.length - 1} /> : null;
}

function Prompt({ ask, more }: { ask: GithubImageAsk; more: number }) {
  const [busy, setBusy] = useState(false);
  const [always, setAlways] = useState(false);
  const [picture, setPicture] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  // what was typed or clicked for something else as this came up answers nothing: Upload waits until
  // the picture has been there a moment, and a key held down or pressed again at once doesn't count
  const [since] = useState(() => performance.now());
  const seenAt = useRef<number | null>(null);
  const [seen, setSeen] = useState(false);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    if (!seen) return;
    seenAt.current = performance.now();
    const t = window.setTimeout(() => setReady(true), FRESH_MS);
    return () => clearTimeout(t);
  }, [seen]);
  const guard = (e: React.KeyboardEvent) => { if (leftOver(e.nativeEvent, seenAt.current ?? since, performance.now())) e.preventDefault(); };
  useEffect(() => { api.githubImagePicture(ask.id).then(setPicture, (e) => setError(errMsg(e))); }, [ask.id]);
  const answer = async (ok: boolean) => {
    setBusy(true);
    try {
      await api.githubImageAnswer(ask.id, ok, ok && always);
    } catch (e) {
      if (ok) toast.error(errMsg(e));
    } finally {
      without(ask.id);
    }
  };
  const mine = ask.by === "You";
  return (
    <Dialog
      open
      onClose={() => { if (settled(since, performance.now())) void answer(false); }}
      title={<span className="inline-flex items-center gap-2"><ImageUp className="size-4" />Upload this image to GitHub?</span>}
      width={600}
      footer={
        <>
          {more > 0 && <span className="mr-auto text-[12px] text-muted">{more} more waiting</span>}
          <Button autoFocus onKeyDown={guard} onClick={() => void answer(false)} disabled={busy}>Don't upload</Button>
          {/* only what the user could see */}
          <Button variant="primary" onKeyDown={guard} onClick={() => { if (settled(seenAt.current, performance.now())) void answer(true); }} disabled={busy || !ready}>Upload</Button>
        </>
      }
    >
      <div className="space-y-2.5 text-[13px]">
        <p>
          {mine ? "This image goes" : <><b>{ask.by}</b> wants to put this image</>} in <span className="font-mono">{ask.repo}</span> on {ask.host}
          {ask.number != null && <>, for <b>#{ask.number}</b>{ask.title ? ` ${ask.title}` : ""}</>}.
        </p>
        {/* (lower on a short window: what's below it, the checkbox's warning last, shows without a scroll) */}
        <div className="flex max-h-[min(42vh,calc(88vh-400px))] min-h-24 items-center justify-center overflow-hidden rounded-md border border-line bg-raised p-2">
          {picture && !error
            ? <img src={picture} alt={ask.file} className="max-h-[max(78px,min(40vh,calc(88vh-418px)))] max-w-full object-contain" onLoad={() => setSeen(true)} onError={() => setError("This isn't an image DevCat can show, so it can't be uploaded.")} />
            : <span className="text-[12px] text-muted">{error ?? "Loading the image…"}</span>}
        </div>
        <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-[12px]">
          <dt className="text-muted">File</dt><dd className="selectable break-all">{ask.file} ({fmtSize(ask.size)}, metadata removed)</dd>
          <dt className="text-muted">Goes to</dt><dd className="selectable break-all font-mono">{ask.branch} / {ask.path}</dd>
          <dt className="text-muted">Account</dt><dd>{ask.account}</dd>
        </dl>
        {ask.public
          ? <p className="flex items-start gap-1.5 text-[12px] text-warn"><Badge tone="warn">Public</Badge><span>This repository is public: anyone on the internet can see the image. Check it for names, addresses and data that aren't theirs to see.</span></p>
          : <p className="text-[12px] text-muted">Everyone who can see the repository can see the image, and it stays in the branch's history.</p>}
        {ask.always && (
          <div>
            <Checkbox label="Always upload to this repository" checked={always} onChange={(on) => { if (ready) setAlways(on); }} />
            <p className="mt-0.5 pl-5 text-[12px] text-warn">Later images then go up before anyone looks at them, so names or client data in a screenshot become visible to everyone who can see the repository.</p>
          </div>
        )}
      </div>
    </Dialog>
  );
}

type Form = { source: GithubImageSource; what: string; repo: string; number: string; name: string };
const useForm = create<{ form: Form | null; busy: boolean }>(() => ({ form: null, busy: false }));

/** "Copy as GitHub image link…" for `source`; `what` names it for the user. */
export async function githubImageLink(source: GithubImageSource, what: string, name: string): Promise<void> {
  const repo = await api.githubImageRepo(source).catch(() => null);
  useForm.setState({ form: { source, what, repo: repo ?? "", number: "", name }, busy: false });
}

export function GithubImageDialog() {
  const { form, busy } = useForm();
  if (!form) return null;
  const set = (p: Partial<Form>) => useForm.setState({ form: { ...form, ...p } });
  const n = form.number.trim().replace(/^#/, "");
  const bad = n !== "" && !/^[1-9]\d{0,8}$/.test(n);
  const ready = /^[\w.-]+\/[\w.-]+$/.test(form.repo.trim()) && !bad && !busy;
  const go = async () => {
    if (!ready) return;
    useForm.setState({ busy: true });
    try {
      const link = await api.githubImageLink(form.source, form.repo.trim(), n ? Number(n) : null, form.name.trim() || null);
      await writeClipboard(link.markdown).then(
        () => toast.success("Image link copied", { description: link.existed ? "The same image was there already." : link.url }),
        () => toast.success("Image uploaded", { description: link.markdown, duration: 30000 }),
      );
      useForm.setState({ form: null });
    } catch (e) {
      toast.error(errMsg(e));
    } finally {
      useForm.setState({ busy: false });
    }
  };
  const enter = (e: React.KeyboardEvent) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) void go(); };
  return (
    <Dialog
      open
      onClose={() => { if (!busy) useForm.setState({ form: null }); }}
      title="Copy as GitHub image link"
      width={440}
      footer={<Button variant="primary" loading={busy} disabled={!ready} onClick={() => void go()}>Continue</Button>}
    >
      <div className="space-y-3" onKeyDown={enter}>
        <p className="text-[12px] text-muted">Uploads {form.what} to the repository's <span className="font-mono">devcat-assets</span> branch and copies the Markdown that shows it in an issue, pull request or comment. DevCat shows you the image before it's uploaded, unless you chose to always upload to that repository.</p>
        <Field label="Repository (owner/name)"><Input autoFocus value={form.repo} onChange={(e) => set({ repo: e.target.value })} spellCheck={false} /></Field>
        <Field label="Issue or pull request (optional)" hint={bad ? "A number, like 212." : undefined}><Input value={form.number} onChange={(e) => set({ number: e.target.value })} placeholder="#212" /></Field>
        <Field label="Name"><Input value={form.name} onChange={(e) => set({ name: e.target.value })} spellCheck={false} /></Field>
      </div>
    </Dialog>
  );
}
