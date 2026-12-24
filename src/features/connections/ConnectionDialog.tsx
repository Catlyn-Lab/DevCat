// New / edit connection dialog, driven by useUi().connectionDialog ({ id, kind, projectId }).
// Also hosts the global confirm/prompt dialogs (<DialogHost/>) and the Sync MCP / project code
// folders dialogs, since AppShell mounts this once.
import clsx from "clsx";
import { ArrowLeft, CheckCircle2, PlugZap, XCircle } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { Button, Dialog, ErrorBox, Spinner } from "../../components/ui";
import { KIND_META, KindIcon } from "../../components/ui/KindIcon";
import { api, errMsg } from "../../lib/api";
import type { ConnectionConfig, ConnectionKind } from "../../lib/types";
import { newConnection, useConnections } from "../../store/connections";
import { useUi } from "../../store/ui";
import {
  AdvancedSection, DockerSection, IdentitySection, JdbcSection, KubernetesSection, RabbitSection, ServerSection, SqliteSection, SshSection, SshSessionSection,
  SslSection, SSH_KINDS, SSL_KINDS, suggestName, URL_KINDS, emptySsh, badPort, PORT_MESSAGE, type Problem,
} from "./dialog/sections";
import { isVariant } from "../ssh/variants";
import { DialogHost } from "./dialogs";
import { McpActivityDialog } from "./mcp/McpActivityDialog";
import { McpSyncDialog } from "./mcp/McpSyncDialog";
import { ProjectAgentsDialog } from "./mcp/ProjectAgentsDialog";

export default function ConnectionDialog() {
  const state = useUi((s) => s.connectionDialog);
  return (
    <>
      {state && <ConnectionDialogInner key={`${state.id ?? "new"}:${state.kind ?? ""}:${state.projectId ?? ""}:${state.parentId ?? ""}`} id={state.id} kind={state.kind as ConnectionKind | undefined} projectId={state.projectId ?? (state.id ? null : useConnections.getState().focusProjectId)} parentId={state.parentId ?? null} />}
      <McpSyncDialog />
      <McpActivityDialog />
      <ProjectAgentsDialog />
      <DialogHost />
    </>
  );
}

const KINDS = Object.keys(KIND_META) as ConnectionKind[];

const KIND_BLURB: Record<ConnectionKind, string> = {
  postgres: "PostgreSQL, CockroachDB, Timescale, Supabase",
  mysql: "MySQL, MariaDB, PlanetScale, TiDB",
  sqlite: "Database file, local or over SSH",
  mssql: "Microsoft SQL Server, Azure SQL",
  mongodb: "MongoDB, Atlas, DocumentDB",
  redis: "Redis, Valkey, KeyDB",
  kubernetes: "Clusters from your kubeconfig",
  rabbitmq: "Management HTTP API",
  docker: "Containers, images, volumes: this computer or a remote engine",
  ssh: "Terminal, SFTP and agents on a server",
  jdbc: "Any database with a JDBC driver: SQLBase, Oracle, Db2…",
};

/** Kinds with a Host field that falls back to localhost when left empty. */
const HOST_KINDS: ConnectionKind[] = ["postgres", "mysql", "mssql", "mongodb", "redis", "rabbitmq"];

type Section = "general" | "ssl" | "ssh" | "advanced";
type TestState = { status: "idle" } | { status: "testing" } | { status: "ok"; message: string } | { status: "error"; message: string };

/** `parentId`: a new variant of that SSH session. */
function freshConfig(kind: ConnectionKind, projectId: string | null, parentId: string | null = null): ConnectionConfig {
  const c = newConnection(kind, projectId);
  if (kind === "ssh" && parentId) {
    c.host = "";
    c.port = null;
    c.password = null;
    c.options = { parent: parentId };
    return c;
  }
  c.port = KIND_META[kind].defaultPort ?? null;
  if (kind === "sqlite" || kind === "kubernetes" || kind === "docker" || kind === "ssh" || kind === "jdbc") c.host = "";
  // Empty = 22, or the port of a ~/.ssh/config alias.
  if (kind === "ssh") c.port = null;
  if (kind === "redis") c.database = "0";
  if (kind === "rabbitmq") {
    c.database = "/";
    c.options = { managementPort: "15672", useTls: "false" };
  }
  return c;
}

function ConnectionDialogInner({ id, kind, projectId, parentId }: { id: string | null; kind?: ConnectionKind; projectId: string | null; parentId: string | null }) {
  const close = useUi((s) => s.closeConnectionDialog);
  const editing = !!id;
  const validKind = kind && KINDS.includes(kind) ? kind : undefined;

  const [cfg, setCfg] = useState<ConnectionConfig | null>(() => (!editing && validKind ? freshConfig(validKind, projectId, parentId) : null));
  const [loadError, setLoadError] = useState<string | null>(null);
  const [useUrl, setUseUrl] = useState(false);
  const [section, setSection] = useState<Section>("general");
  const [test, setTest] = useState<TestState>({ status: "idle" });
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const form = useRef<HTMLFormElement>(null);
  // what was filled in for a type, kept while another one is picked
  const drafts = useRef(new Map<ConnectionKind, { cfg: ConnectionConfig; useUrl: boolean }>());

  useEffect(() => {
    if (problem) form.current?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus();
  }, [problem]);

  useEffect(() => {
    if (!id) return;
    let cancelled = false;
    api.getConnection(id)
      .then((c) => {
        if (cancelled) return;
        setCfg({ ...c, options: { ...(c.options ?? {}) } });
        setUseUrl(!!c.url);
      })
      .catch((e) => !cancelled && setLoadError(errMsg(e)));
    return () => { cancelled = true; };
  }, [id]);

  const set = (patch: Partial<ConnectionConfig>) => {
    setCfg((c) => (c ? { ...c, ...patch } : c));
    setTest({ status: "idle" });
    setProblem(null);
  };
  const setOpt = (key: string, value: string | null) => {
    setCfg((c) => {
      if (!c) return c;
      const options = { ...c.options };
      if (value === null) delete options[key]; else options[key] = value;
      return { ...c, options };
    });
    setTest({ status: "idle" });
    setProblem(null);
  };

  const pickKind = (k: ConnectionKind) => {
    const draft = drafts.current.get(k);
    setCfg(draft?.cfg ?? freshConfig(k, projectId));
    setUseUrl(draft?.useUrl ?? false);
    setSection("general");
    setTest({ status: "idle" });
    setProblem(null);
  };

  const backToKinds = () => {
    if (cfg) drafts.current.set(cfg.kind, { cfg, useUrl });
    setCfg(null);
  };

  /** Whether a new connection's form was filled in at all (an emptied field counts as untouched). */
  const filledIn = (c: ConnectionConfig) => {
    const text = (v: ConnectionConfig) => JSON.stringify(v, (_, x) => (x === "" ? null : x));
    return text(c) !== text(freshConfig(c.kind, c.projectId ?? null, parentId));
  };

  /** Normalize the form state into what the backend expects. */
  const finalize = (c: ConnectionConfig): ConnectionConfig => {
    const out: ConnectionConfig = { ...c, options: { ...c.options } };
    out.name = c.name.trim() || suggestName(c);
    if (c.kind === "jdbc") out.url = c.url?.trim() || null;
    // DevCat fingerprints the driver jars itself when it saves; the dialog's Test uses what's named
    if (c.kind === "jdbc") delete out.options.jarHashes;
    else if (!URL_KINDS.includes(c.kind) || !useUrl) out.url = null;
    else out.url = c.url?.trim() || null;
    if (!SSH_KINDS.includes(c.kind)) out.ssh = null;
    else if (out.ssh && !out.ssh.enabled && !out.ssh.host) out.ssh = null;
    if (!SSL_KINDS.includes(c.kind)) out.sslMode = null;
    if (c.kind === "rabbitmq") {
      // Placeholders say guest/guest — make an empty login actually mean that.
      if (!c.user.trim()) {
        out.user = "guest";
        if (!c.password) out.password = "guest";
      }
      // Remember the URL for the "AMQP URL" view, minus the password (that goes to the keychain).
      if (out.options.amqpUrl) out.options.amqpUrl = out.options.amqpUrl.trim().replace(/^([a-z]+:\/\/[^:@/]*):[^@/]*@/i, "$1@");
      out.port = c.port ?? 15672;
      out.options.managementPort = String(out.port);
      if (!out.database) out.database = "/";
    }
    if (c.kind === "kubernetes") out.host = "";
    if (c.kind === "docker") out.host = c.host.trim();
    if (c.kind === "ssh") {
      out.host = c.host.trim();
      out.user = c.user.trim();
      out.readOnly = false;
      // Empty fields mean "not set" (ssh / ~/.ssh/config defaults apply; a variant's: its session's).
      for (const k of ["keyPath", "jump", "startDir", "startup"]) {
        const v = out.options[k]?.trim();
        if (v) out.options[k] = v; else delete out.options[k];
      }
    }
    out.group = null;
    out.projectId = c.projectId || null;
    // a port in a field that isn't used (a URL, a tunnel turned off) mustn't stop the save
    if (badPort(out.port) && out.url) out.port = KIND_META[c.kind].defaultPort ?? null;
    if (out.ssh && !out.ssh.enabled && badPort(out.ssh.port)) out.ssh = { ...out.ssh, port: 22 };
    return out;
  };

  /** A port out of range, in a field that is used. */
  const portProblem = (out: ConnectionConfig): Problem | null =>
    badPort(out.port) && (HOST_KINDS.includes(out.kind) || out.kind === "ssh") ? { field: "port", message: PORT_MESSAGE }
      : out.ssh?.enabled && badPort(out.ssh.port) ? { field: "sshPort", message: PORT_MESSAGE }
        : null;

  /** The first thing that stops a save: what the kind needs, then the ports, then a name. */
  const saveProblem = (c: ConnectionConfig, out: ConnectionConfig): Problem | null => {
    if (out.kind === "sqlite" && !out.filePath?.trim()) {
      return { field: "filePath", message: out.ssh?.enabled ? "Type the database file's path on the SSH host." : "Choose a database file." };
    }
    if (out.kind === "jdbc" && !out.url) return { field: "url", message: "Type the JDBC URL." };
    if (out.kind === "jdbc" && !out.options.driverJars?.trim()) return { field: "driverJars", message: "Give the driver's jar." };
    // a variant's empty host is its session's
    if (out.kind === "ssh" && !isVariant(out) && !out.host) return { field: "host", message: "Host is required." };
    const byUrl = useUrl && URL_KINDS.includes(out.kind);
    if (byUrl && !out.url) return { field: "url", message: "URL is required." };
    const port = portProblem(out);
    if (port) return port;
    if (out.name) return null;
    const noHost = HOST_KINDS.includes(c.kind) && !byUrl && !c.options.amqpUrl && !c.host.trim();
    return noHost
      ? { field: "host", message: "Type a host, or a name to connect to localhost." }
      : { field: "name", message: "Name is required." };
  };

  const showProblem = (p: Problem) => {
    setProblem(p);
    setSection(p.field === "sshPort" ? "ssh" : "general");
  };

  const runTest = async () => {
    if (!cfg) return;
    const out = finalize(cfg);
    const bad = portProblem(out);
    if (bad) return showProblem(bad);
    setTest({ status: "testing" });
    try {
      const v = await api.testConnection(out);
      setTest({ status: "ok", message: v || "Connected" });
    } catch (e) {
      setTest({ status: "error", message: errMsg(e) });
    }
  };

  const submit = async () => {
    if (!cfg || saving) return;
    const out = finalize(cfg);
    const stop = saveProblem(cfg, out);
    if (stop) return showProblem(stop);
    setSaving(true);
    try {
      const saved = await useConnections.getState().save(out);
      toast.success(editing ? `Saved ${saved.name}` : `Added ${saved.name}`);
      close();
    } catch (e) {
      toast.error(`Could not save connection: ${errMsg(e)}`);
    } finally {
      setSaving(false);
    }
  };

  // ---- step 1: kind picker
  if (!editing && !cfg) {
    return (
      <Dialog open title="New connection" width={640} onClose={close} dirty={[...drafts.current.values()].some((d) => filledIn(d.cfg))}>
        <div className="grid grid-cols-2 gap-2">
          {KINDS.map((k, i) => (
            <button
              key={k}
              autoFocus={i === 0}
              onClick={() => pickKind(k)}
              className="flex items-center gap-3 rounded-lg border border-line bg-app px-3 py-2.5 text-left hover:border-accent/60 hover:bg-raised focus-visible:border-accent"
            >
              <span className="flex size-9 shrink-0 items-center justify-center rounded-md bg-raised">
                <KindIcon kind={k} className="size-5" />
              </span>
              <span className="min-w-0">
                <span className="block text-[13px] font-medium">{KIND_META[k].label}</span>
                <span className="block truncate text-[11px] text-muted">{KIND_BLURB[k]}</span>
              </span>
            </button>
          ))}
        </div>
      </Dialog>
    );
  }

  // ---- loading existing profile
  if (!cfg) {
    return (
      <Dialog open title="Edit connection" width={640} onClose={close}>
        {loadError ? <ErrorBox error={loadError} /> : <div className="flex h-40 items-center justify-center"><Spinner /></div>}
      </Dialog>
    );
  }

  const variant = isVariant(cfg);
  const variantOf = variant ? useConnections.getState().byId(cfg.options.parent)?.name : undefined;
  const sections: { id: Section; label: string }[] = [
    { id: "general", label: "General" },
    ...(SSL_KINDS.includes(cfg.kind) && !(useUrl && URL_KINDS.includes(cfg.kind)) ? [{ id: "ssl" as const, label: "SSL / TLS" }] : []),
    ...(SSH_KINDS.includes(cfg.kind) ? [{ id: "ssh" as const, label: cfg.ssh?.enabled ? "SSH ●" : "SSH" }] : []),
    { id: "advanced", label: "Advanced" },
  ];
  const activeSection = sections.some((s) => s.id === section) ? section : "general";
  const sp = { cfg, set, setOpt, problem };

  const title = (
    <span className="flex items-center gap-2">
      {!editing && !validKind && (
        <button type="button" title="Choose another type" onClick={backToKinds} className="-ml-1 rounded p-0.5 text-muted hover:bg-hover hover:text-fg">
          <ArrowLeft className="size-4" />
        </button>
      )}
      <KindIcon kind={cfg.kind} />
      {editing ? `Edit ${cfg.name || (variant ? "variant" : "connection")}`
        : variant ? `New variant of ${variantOf ?? "session"}`
        : `New ${KIND_META[cfg.kind].label} connection`}
    </span>
  );

  return (
    <Dialog
      open
      title={title}
      width={640}
      onClose={close}
      // a new one is compared with an untouched form: what was typed for another type doesn't count
      dirty={editing ? undefined : filledIn(cfg)}
      footer={
        <>
          <Button type="button" onClick={runTest} loading={test.status === "testing"} className="mr-auto">
            {test.status !== "testing" && <PlugZap className="size-3.5" />}Test connection
          </Button>
          <Button type="button" onClick={close}>Cancel</Button>
          <Button type="submit" form="devcat-conn-form" variant="primary" loading={saving}>{editing ? "Save" : "Add connection"}</Button>
        </>
      }
    >
      <form
        ref={form}
        id="devcat-conn-form"
        autoComplete="off"
        onSubmit={(e) => { e.preventDefault(); submit(); }}
        className="flex min-h-[340px] flex-col"
      >
        <div className="-mx-4 -mt-4 mb-4 flex gap-0.5 border-b border-line px-4">
          {sections.map((s) => (
            <button
              type="button"
              key={s.id}
              onClick={() => setSection(s.id)}
              className={clsx(
                "-mb-px border-b-2 px-3 py-2 text-xs font-medium",
                activeSection === s.id ? "border-accent text-fg" : "border-transparent text-muted hover:text-fg",
              )}
            >
              {s.label}
            </button>
          ))}
        </div>

        <div className="flex flex-col gap-2.5">
          {activeSection === "general" && (
            <>
              <IdentitySection {...sp} noProject={variant} />
              <div className="my-1 h-px bg-line" />
              {cfg.kind === "sqlite" ? <SqliteSection {...sp} />
                : cfg.kind === "kubernetes" ? <KubernetesSection {...sp} />
                : cfg.kind === "rabbitmq" ? <RabbitSection {...sp} />
                : cfg.kind === "docker" ? <DockerSection {...sp} />
                : cfg.kind === "ssh" ? <SshSessionSection {...sp} />
                : cfg.kind === "jdbc" ? <JdbcSection {...sp} />
                : <ServerSection {...sp} useUrl={useUrl} setUseUrl={(v) => { setUseUrl(v); setTest({ status: "idle" }); }} />}
            </>
          )}
          {activeSection === "ssl" && <SslSection {...sp} />}
          {activeSection === "ssh" && <SshSection {...sp} cfg={{ ...cfg, ssh: cfg.ssh ?? emptySsh() }} />}
          {activeSection === "advanced" && <AdvancedSection {...sp} />}
        </div>

        <div className="mt-auto pt-4">
          {test.status === "ok" && (
            <div className="selectable flex items-start gap-2 rounded-md border border-ok/30 bg-ok/10 px-3 py-2 text-xs text-ok">
              <CheckCircle2 className="mt-px size-3.5 shrink-0" />
              <span className="min-w-0 break-words"><b className="font-semibold">Connected.</b> {test.message}</span>
            </div>
          )}
          {test.status === "error" && (
            <div className="selectable flex max-h-32 items-start gap-2 overflow-auto rounded-md border border-danger/30 bg-danger/10 px-3 py-2 font-mono text-xs text-danger">
              <XCircle className="mt-px size-3.5 shrink-0" />
              <span className="min-w-0 whitespace-pre-wrap break-words">{test.message}</span>
            </div>
          )}
        </div>
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
