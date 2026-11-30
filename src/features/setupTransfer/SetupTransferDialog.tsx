// "Export setup…" / "Import setup…" (Settings menu, Connections right-click): move everything to
// another computer in one passphrase-protected file. The window sends only paths, the passphrase and
// choices; passwords and files are read and written by DevCat itself (`setup_transfer`).
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import clsx from "clsx";
import { AlertTriangle, FileDown, FileUp, KeyRound } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { Button, Checkbox, Dialog, Input } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { broadcast } from "../../lib/windows";
import { useConnections } from "../../store/connections";
import { useBookmarks } from "../connections/bookmarks/store";
import { useNotes } from "../notes/store";
import { importQuickCommands, useQuickCommands } from "../terminal/quickCommands";
import { MIN_PASSPHRASE, ROLE_LABEL, fmtSize, setupApi, type Cats, type ExportScan, type ImportMode, type ImportPreview, type ImportResult } from "./api";

type Which = "export" | "import" | null;
const useOpen = create<{ which: Which; set: (w: Which) => void }>((set) => ({ which: null, set: (which) => set({ which }) }));

export const openSetupExport = () => useOpen.getState().set("export");
export const openSetupImport = () => useOpen.getState().set("import");

const ALL: Cats = { connections: true, network: true, notes: true, quickCommands: true };
const FILTERS = [{ name: "DevCat setup", extensions: ["devcat"] }];

export function SetupTransferDialog() {
  const which = useOpen((s) => s.which);
  const close = () => useOpen.getState().set(null);
  if (which === "export") return <ExportDialog onClose={close} />;
  if (which === "import") return <ImportDialog onClose={close} />;
  return null;
}

function CatBoxes({ cats, set, counts, only }: { cats: Cats; set: (c: Cats) => void; counts: Partial<Record<keyof Cats, string>>; only?: Cats }) {
  const rows: [keyof Cats, string][] = [
    ["connections", "Connections, projects, bookmarks, saved queries"],
    ["network", "VPNs and tunnels"],
    ["notes", "Notes"],
    ["quickCommands", "Quick commands"],
  ];
  return (
    <div className="grid gap-1.5">
      {rows.filter(([k]) => !only || only[k]).map(([k, label]) => (
        <div key={k} className="flex items-center justify-between gap-3">
          <Checkbox label={label} checked={cats[k]} onChange={(v) => set({ ...cats, [k]: v })} />
          <span className="text-[11.5px] text-muted">{counts[k]}</span>
        </div>
      ))}
    </div>
  );
}

function SecretWarning() {
  return (
    <div className="flex gap-2 rounded-md border border-warn/30 bg-warn/10 p-2 text-[12px] text-fg/90">
      <KeyRound className="mt-0.5 size-3.5 shrink-0 text-warn" />
      <span>The file holds every password and key it includes. Keep it private, and don't forget the passphrase: there is no way to open the file without it.</span>
    </div>
  );
}

function ExportDialog({ onClose }: { onClose: () => void }) {
  const [cats, setCats] = useState<Cats>(ALL);
  const [scan, setScan] = useState<ExportScan | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [pass, setPass] = useState("");
  const [pass2, setPass2] = useState("");
  const [busy, setBusy] = useState(false);
  const quick = useQuickCommands((s) => s.commands);

  useEffect(() => {
    let live = true;
    setupApi.scan(cats).then((s) => {
      if (!live) return;
      setScan(s);
      setPicked(new Set(s.files.filter((f) => f.defaultOn && f.size != null).map((f) => f.key)));
    }).catch((e) => toast.error(errMsg(e)));
    return () => { live = false; };
  }, [cats]);

  const c = scan?.counts;
  const counts = c ? {
    connections: `${c.connections} connections · ${c.projects} projects`,
    network: `${c.network}`,
    notes: `${c.notes}`,
    quickCommands: `${quick.length}`,
  } : {};
  const short = pass.length > 0 && [...pass].length < MIN_PASSPHRASE;
  const mismatch = pass2.length > 0 && pass !== pass2;
  const ready = !!scan && [...pass].length >= MIN_PASSPHRASE && pass === pass2 && Object.values(cats).some(Boolean);
  const warnSplit = cats.connections !== cats.network;

  const run = async () => {
    const date = new Date().toISOString().slice(0, 10);
    let path: string | null;
    try {
      path = await saveDialog({ defaultPath: `DevCat setup ${date}.devcat`, filters: FILTERS });
    } catch (e) {
      toast.error(errMsg(e));
      return;
    }
    if (!path) return;
    setBusy(true);
    try {
      const r = await setupApi.export(path, pass, cats, [...picked], cats.quickCommands ? quick : []);
      toast.success(`Saved ${r.path}`, { description: `${r.counts.connections} connections, ${r.counts.network} VPNs / tunnels, ${r.counts.notes} notes, ${r.counts.quickCommands} quick commands, ${r.files} files` });
      if (r.skipped.length) toast.warning(`Left out ${r.skipped.length} file(s)`, { description: r.skipped.join("\n") });
      onClose();
    } catch (e) {
      toast.error(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open onClose={onClose} title={<span className="flex items-center gap-2"><FileDown className="size-4" />Export setup</span>} width={620}
      footer={<><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!ready} loading={busy} onClick={() => void run()}>Export…</Button></>}>
      <div className="space-y-4 text-[13px]">
        <p className="text-muted">One file to set up DevCat on another computer: import it there with Settings → Import setup.</p>
        <CatBoxes cats={cats} set={setCats} counts={counts} />
        {warnSplit && <div className="text-[12px] text-warn">Connections and VPNs refer to each other: moving one without the other can leave a connection without its VPN.</div>}
        {scan && scan.files.length > 0 && (
          <div className="space-y-1.5">
            <div className="text-[11px] font-semibold tracking-wider text-muted uppercase">Files the settings use</div>
            <div className="max-h-56 overflow-auto rounded-md border border-line">
              {scan.files.map((f) => (
                <label key={f.key} className={clsx("flex items-start gap-2 border-b border-line/60 px-2 py-1.5 last:border-b-0", f.size == null ? "opacity-60" : "cursor-pointer hover:bg-hover")}>
                  <input type="checkbox" className="mt-0.5 accent-[var(--color-accent)]" disabled={f.size == null} checked={picked.has(f.key)}
                    onChange={(e) => setPicked((p) => { const n = new Set(p); if (e.target.checked) n.add(f.key); else n.delete(f.key); return n; })} />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate font-mono text-[11.5px]" title={f.key}>{f.key}</span>
                    <span className="block text-[11px] text-muted">{ROLE_LABEL[f.role]} · {f.usedBy.join(", ")}</span>
                  </span>
                  <span className="shrink-0 text-[11px] text-muted">{f.size == null ? "not found" : fmtSize(f.size)}</span>
                </label>
              ))}
            </div>
            <div className="text-[11.5px] text-faint">SQLite databases are data, so they're left out unless you tick them.</div>
          </div>
        )}
        <div className="grid grid-cols-2 gap-2">
          <Input type="password" placeholder={`Passphrase (at least ${MIN_PASSPHRASE} characters)`} value={pass} onChange={(e) => setPass(e.target.value)} autoFocus />
          <Input type="password" placeholder="Passphrase again" value={pass2} onChange={(e) => setPass2(e.target.value)} />
        </div>
        {(short || mismatch) && <div className="text-[12px] text-danger">{short ? `At least ${MIN_PASSPHRASE} characters` : "The passphrases differ"}</div>}
        <SecretWarning />
      </div>
    </Dialog>
  );
}

function reloadAll() {
  void useConnections.getState().load().then(() => broadcast({ kind: "connections" }));
  void useNotes.getState().load().then(() => broadcast({ kind: "notes" }));
  void useBookmarks.getState().load().then(() => broadcast({ kind: "bookmarks" }));
}

function ImportDialog({ onClose }: { onClose: () => void }) {
  const [path, setPath] = useState<string | null>(null);
  const [pass, setPass] = useState("");
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [cats, setCats] = useState<Cats>(ALL);
  const [mode, setMode] = useState<ImportMode>("merge");
  const [result, setResult] = useState<ImportResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const localQuick = useQuickCommands((s) => s.commands);

  const close = () => {
    if (preview && !result) void setupApi.cancel(preview.token).catch(() => {});
    onClose();
  };

  const pick = async () => {
    try {
      const p = await openDialog({ multiple: false, directory: false, filters: [...FILTERS, { name: "All files", extensions: ["*"] }] });
      if (typeof p === "string") setPath(p);
    } catch (e) {
      toast.error(errMsg(e));
    }
  };

  const openFile = async () => {
    if (!path) return;
    setBusy(true);
    setError(null);
    try {
      const p = await setupApi.open(path, pass);
      setPreview(p);
      setCats({ ...p.has });
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const run = async () => {
    if (!preview) return;
    setBusy(true);
    setError(null);
    try {
      const r = await setupApi.apply(preview.token, mode, cats);
      if (r.quickCommands) importQuickCommands(r.quickCommands, mode);
      reloadAll();
      setResult(r);
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const quickCounts = useMemo(() => {
    const q = preview?.quickCommands ?? [];
    const update = q.filter((c) => localQuick.some((l) => l.id === c.id)).length;
    return { total: q.length, new: q.length - update, update, delete: localQuick.filter((l) => !q.some((c) => c.id === l.id)).length };
  }, [preview, localQuick]);

  const title = <span className="flex items-center gap-2"><FileUp className="size-4" />Import setup</span>;

  if (result) {
    const s = result.saved;
    return (
      <Dialog open onClose={onClose} title={title} width={620} footer={<Button variant="primary" onClick={onClose}>Done</Button>}>
        <div className="space-y-3 text-[13px]">
          <p>
            Imported {s.connections} connections, {s.projects} projects, {s.network} VPNs / tunnels, {s.notes} notes, {s.bookmarks} bookmarks,{" "}
            {s.savedQueries} saved queries{result.quickCommands ? `, ${result.quickCommands.length} quick commands` : ""} and {s.files} files
            {s.deleted ? `; deleted ${s.deleted} items this computer had` : ""}.
          </p>
          <Notes title="Check on this computer" tone="warn" items={result.warnings} />
          <Notes title="Not imported" tone="danger" items={result.skipped} />
          <p className="text-[12px] text-muted">VPN auto-connect is off for every imported profile: turn it back on where you want it.</p>
        </div>
      </Dialog>
    );
  }

  if (!preview) {
    return (
      <Dialog open onClose={close} title={title} width={560}
        footer={<><Button variant="ghost" onClick={close}>Cancel</Button><Button variant="primary" disabled={!path || !pass} loading={busy} onClick={() => void openFile()}>Open</Button></>}>
        <div className="space-y-3 text-[13px]">
          <p className="text-muted">Pick a file made with Export setup on another computer. You'll see what's in it before anything changes.</p>
          <div className="flex items-center gap-2">
            <Button onClick={() => void pick()}>Choose file…</Button>
            <span className="min-w-0 flex-1 truncate font-mono text-[11.5px] text-muted" title={path ?? ""}>{path ?? "No file chosen"}</span>
          </div>
          <Input type="password" placeholder="Passphrase" value={pass} onChange={(e) => setPass(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Enter" && path && pass) void openFile(); }} />
          {error && <div className="text-[12px] text-danger">{error}</div>}
        </div>
      </Dialog>
    );
  }

  const p = preview;
  const line = (c: { total: number; new: number; update: number; delete: number }) =>
    `${c.total}${c.total ? ` (${c.new} new, ${c.update} update${mode === "replace" && c.delete ? `, ${c.delete} deleted here` : ""})` : ""}`;
  const counts = {
    connections: `${line(p.connections)} · ${p.projects.total} projects`,
    network: line(p.network),
    notes: line(p.notes),
    quickCommands: line(quickCounts),
  };
  const deletes = (cats.connections ? p.connections.delete + p.bookmarks.delete + p.savedQueries.delete : 0) + (cats.network ? p.network.delete : 0)
    + (cats.notes ? p.notes.delete : 0) + (cats.quickCommands ? quickCounts.delete : 0);
  const fileKinds = Object.entries(p.files.reduce<Record<string, number>>((m, f) => ({ ...m, [ROLE_LABEL[f.role]]: (m[ROLE_LABEL[f.role]] ?? 0) + 1 }), {}))
    .map(([k, n]) => `${n} ${k}`).join(", ");

  return (
    <Dialog open onClose={close} title={title} width={640}
      footer={<><Button variant="ghost" onClick={close}>Cancel</Button>
        <Button variant={mode === "replace" && deletes ? "danger" : "primary"} disabled={!Object.values(cats).some(Boolean)} loading={busy} onClick={() => void run()}>Import</Button></>}>
      <div className="space-y-4 text-[13px]">
        <div className="text-[12px] text-muted">
          Made on {p.os === "macos" ? "macOS" : p.os === "windows" ? "Windows" : "Linux"} with DevCat {p.appVersion}, {new Date(p.createdAt).toLocaleString()}
        </div>
        <CatBoxes cats={cats} set={setCats} counts={counts} only={p.has} />
        {p.files.length > 0 && <div className="text-[12px] text-muted">Files: {fileKinds}</div>}
        <div className="grid gap-1.5">
          <Radio checked={mode === "merge"} onChange={() => setMode("merge")} label="Merge" hint="Keep what this computer has; items in the file replace the same items here." />
          <Radio checked={mode === "replace"} onChange={() => setMode("replace")} label="Replace"
            hint={`Make this computer match the file in the ticked categories${deletes ? `: deletes ${deletes} items that aren't in the file` : ""}. Projects are never deleted.`}
            danger={!!deletes} />
        </div>
        <Notes title="Project folders not on this computer (left out)" tone="muted" items={p.droppedFolders} />
        <Notes title="Look like duplicates (both are kept)" tone="muted" items={p.duplicates} />
        {error && <div className="text-[12px] text-danger">{error}</div>}
      </div>
    </Dialog>
  );
}

function Radio({ checked, onChange, label, hint, danger }: { checked: boolean; onChange: () => void; label: string; hint: string; danger?: boolean }) {
  return (
    <label className="flex cursor-pointer items-start gap-2">
      <input type="radio" className="mt-1 accent-[var(--color-accent)]" checked={checked} onChange={onChange} />
      <span>
        <span className="font-medium">{label}</span>
        <span className={clsx("block text-[12px]", checked && danger ? "text-danger" : "text-muted")}>{hint}</span>
      </span>
    </label>
  );
}

function Notes({ title, items, tone }: { title: string; items: string[]; tone: "warn" | "danger" | "muted" }) {
  if (!items.length) return null;
  return (
    <div className="space-y-1">
      <div className={clsx("flex items-center gap-1.5 text-[11px] font-semibold tracking-wider uppercase", tone === "warn" ? "text-warn" : tone === "danger" ? "text-danger" : "text-muted")}>
        {tone !== "muted" && <AlertTriangle className="size-3" />}{title}
      </div>
      <ul className="selectable max-h-40 list-disc space-y-0.5 overflow-auto pl-5 text-[12px] text-fg/85">
        {items.map((t, i) => <li key={i}>{t}</li>)}
      </ul>
    </div>
  );
}
