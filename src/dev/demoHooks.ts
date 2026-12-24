// `vite --mode demo` only: handles for promo/capture.mjs to put the UI in a known state.
import { emit } from "@tauri-apps/api/event";
import { openClaudeWorkspace } from "../features/claude/open";
import { useWorkspace } from "../features/claude/sidebar/workspace";
import { openGitRepo } from "../features/git/open";
import { openNote, useNotes } from "../features/notes/store";
import { useMobile } from "../features/mobile/store";
import { openIntegrations } from "../features/integrations/store";
import { openMemory } from "../features/memory/MemoryDialog";
import { openSetup, startTour } from "../features/onboarding/store";
import { useConnections } from "../store/connections";
import { openTab, useTabs } from "../store/tabs";
import { useUi } from "../store/ui";

declare global {
  interface Window { __demo?: unknown }
}

const githubImage = () => emit("github-image-confirm", {
  id: "gi-ask", by: "Claude Code", file: "shots/login-500.png", size: 48_213, repo: "acme/shop", host: "github.com", public: false, always: true,
  number: 212, title: "Login answers 500", branch: "devcat-assets", path: "issues/212/2026-12-24-login-500.png", account: "the `gh` command",
});
let uploads = 0;
const githubUploaded = () => emit("github-image-uploaded", { id: `gi-up-${++uploads}`, by: "Claude Code", host: "github.com", repo: "acme/shop", number: 211 + uploads, existed: false });

window.__demo = { useTabs, useUi, useConnections, useNotes, useWorkspace, useMobile, openTab, openClaudeWorkspace, openGitRepo, openNote, openIntegrations, openMemory, openSetup, startTour, githubImage, githubUploaded };
