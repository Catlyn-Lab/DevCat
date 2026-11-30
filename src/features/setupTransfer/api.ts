// Moving DevCat's setup to another computer (`src-tauri/src/setup_transfer/`): one encrypted
// `.devcat` file with the connections, network profiles, notes, quick commands, their passwords
// and the files they point at. Desktop only.
import { invoke } from "@tauri-apps/api/core";
import type { QuickCommand } from "../terminal/quickCommands";

export interface Cats { connections: boolean; network: boolean; notes: boolean; quickCommands: boolean }

export type FileRole = "sshKey" | "sshPub" | "sshConfig" | "kubeconfig" | "kubeFile" | "driverJar" | "sqlite" | "noteImage";

export interface Counts {
  connections: number; projects: number; bookmarks: number; savedQueries: number; network: number; notes: number; quickCommands: number;
}

export interface ScanFile { key: string; name: string; role: FileRole; size: number | null; usedBy: string[]; defaultOn: boolean }
export interface ExportScan { counts: Counts; files: ScanFile[] }
export interface ExportResult { path: string; counts: Counts; files: number; skipped: string[] }

export interface CatPreview { total: number; new: number; update: number; delete: number }
export interface ImportPreview {
  token: string; os: string; appVersion: string; createdAt: string; has: Cats;
  connections: CatPreview; projects: CatPreview; bookmarks: CatPreview; savedQueries: CatPreview; network: CatPreview; notes: CatPreview;
  quickCommands: QuickCommand[];
  files: { name: string; role: FileRole; size: number }[];
  droppedFolders: string[];
  duplicates: string[];
}
export type ImportMode = "merge" | "replace";
export interface ImportResult {
  saved: { connections: number; projects: number; bookmarks: number; savedQueries: number; network: number; notes: number; files: number; deleted: number };
  skipped: string[];
  warnings: string[];
  keyringFailures: number;
  quickCommands: QuickCommand[] | null;
}

export const setupApi = {
  scan: (cats: Cats) => invoke<ExportScan>("setup_export_scan", { cats }),
  export: (path: string, passphrase: string, cats: Cats, files: string[], quickCommands: QuickCommand[]) =>
    invoke<ExportResult>("setup_export", { path, passphrase, cats, files, quickCommands }),
  open: (path: string, passphrase: string) => invoke<ImportPreview>("setup_import_open", { path, passphrase }),
  cancel: (token: string) => invoke<void>("setup_import_cancel", { token }),
  apply: (token: string, mode: ImportMode, cats: Cats) => invoke<ImportResult>("setup_import_apply", { token, mode, cats }),
};

export const ROLE_LABEL: Record<FileRole, string> = {
  sshKey: "SSH key", sshPub: "SSH public key", sshConfig: "SSH config", kubeconfig: "Kubeconfig", kubeFile: "Kubernetes certificate",
  driverJar: "JDBC driver", sqlite: "SQLite database", noteImage: "Note image",
};

export function fmtSize(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

export const MIN_PASSPHRASE = 8;
