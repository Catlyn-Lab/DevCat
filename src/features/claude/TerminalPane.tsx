// xterm.js terminal bound to a backend PTY (iTerm2-like): DevCat palette, ⌘C/⌘V/⌘K (Windows: Ctrl+C
// copies a selection, Ctrl+V pastes), Option-as-Meta, clickable URLs and file paths, restart on Enter after the process exits.
// The PTY lives as long as the component (tabs stay mounted) and restarts when `startKey` changes.
import { openUrl } from "@tauri-apps/plugin-opener";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal, type ILink } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import clsx from "clsx";
import { useEffect, useMemo, useRef, useState } from "react";
import { ActivityDetector } from "./activity";
import { isGrey, noteTyping, rowOf, setScreen } from "./screen";
import { api, errMsg } from "../../lib/api";
import { b64ToBytes } from "./pty";
import { FORGOTTEN, localPty, remotePty } from "../terminal/ptyBackend";
import { followHidden, OutputAcks } from "../terminal/outputAcks";
import { missedTail } from "../terminal/remoteQueue";
import { bytesSource, localPathSource, uploadToComputer, type Source } from "../terminal/remoteUpload";
import { callError, computersApi } from "../computers/api";
import { openComputerFile } from "../computers/remoteFiles";
import { listen } from "@tauri-apps/api/event";
import { openFile, resolvePath } from "./util";
import { openExternally, treeDragPaths } from "../files/format";
import { paneKey } from "../../lib/paneKeys";
import { onFontsChange, terminalFont, terminalZoomKey } from "../appearance/fonts";
import { currentTerminalTheme, followTerminalTheme, useTerminalPrefs } from "../appearance/terminal";
import { enableGpu } from "../../lib/xtermGpu";
import { loadUnicode } from "../../lib/xtermUnicode";
import { clipboardText, copyOnSelect, copyText, EDIT_KEYS, IS_MAC, IS_WIN, programCopy, terminalEditKey } from "../../lib/terminalKeys";
import { useContextMenu, type MenuItem } from "../connections/ContextMenu";
import { droppedPaths, isFileDrag, shellQuote } from "../files/drop";
import { isRemote, remoteHost } from "../../lib/remotePath";
import { toast } from "sonner";
import { Spinner } from "../../components/ui";


const CODE_EXT = new Set(("ts tsx js jsx mjs cjs json md mdx css scss html rs go py rb java kt swift c h cpp hpp cs php sh zsh bash yml yaml toml " +
  "ini sql lua dart scala vue svelte txt lock xml gradle env conf proto graphql").split(" "));
// path(:line(:col)?)? preceded by start / whitespace / quote / bracket; Windows paths too (C:/x/y.html, C:\x\y.html, src\a.ts)
const PATH_RE = /(^|[\s'"`(\[{<])((?:[A-Za-z]:[\\/]|(?:~|\.{1,2})?[\\/]?)(?:[\w.@+-]+[\\/])*[\w@+-][\w.@+-]*\.([A-Za-z][\w]{0,7}))(?::(\d+)(?::(\d+))?)?/g;
// A file name PATH_RE can't take (spaces, like `exports/Akun Simulasi 26 Okt.xlsx`, or an extension it
// doesn't know): the whole of a candidate, linked only when the file is there.
const NAME_RE = /^(?:[A-Za-z]:[\\/]|~?[\\/]|\.{1,2}[\\/])?[^\\/:*?"<>|]+(?:[\\/][^\\/:*?"<>|]+)*\.[A-Za-z][\w]{0,7}$/;

/** Text that may be a file name with spaces: a run in one color (how Claude Code prints `code`, file
 *  names included) or in quotes. `keys`: each character's color (logicalLine). */
function nameCandidates(line: string, keys: string[]): { start: number; text: string }[] {
  const spans: { start: number; text: string }[] = [];
  for (let i = 0; i < line.length; ) {
    let j = i + 1;
    while (j < line.length && keys[j] === keys[i]) j++;
    if (keys[i]) spans.push({ start: i, text: line.slice(i, j) });
    i = j;
  }
  for (const m of line.matchAll(/(["'`])([^"'`]{3,300}?)\1/g)) spans.push({ start: (m.index ?? 0) + 1, text: m[2] });
  const out: { start: number; text: string }[] = [];
  for (const { start, text } of spans) {
    // the name alone, without the spaces or sentence punctuation around it
    const lead = text.length - text.trimStart().length;
    const t = text.trim().replace(/[.,;:!?)\]}>]+$/, "");
    if (t.length < 3 || t.length > 300 || !NAME_RE.test(t) || out.some((o) => o.start === start + lead && o.text === t)) continue;
    out.push({ start: start + lead, text: t });
  }
  return out;
}

/** Turns off what a program that didn't exit cleanly (tmux over a dropped ssh) left on: mouse reports
 *  (moving the mouse would type `ESC[<35;99;27M…` into the next run, the password prompt included,
 *  and count as typing so the saved password isn't sent), focus reports, bracketed paste, the
 *  alternate screen and a hidden cursor; then DECSTR for the rest (keypad / cursor-key modes, scroll
 *  region, colours). DECSTR alone leaves the mouse modes on in xterm.js. */
const RESET_MODES = "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1004l\x1b[?2004l\x1b[?1049l\x1b[?25h\x1b[!p";

/** Whether a file is there (a few seconds' memory, so hovering doesn't ask again and again). */
const seen = new Map<string, { there: boolean; at: number }>();
async function fileThere(abs: string): Promise<boolean> {
  const hit = seen.get(abs);
  if (hit && Date.now() - hit.at < 10_000) return hit.there;
  const there = await api.fsStamp(abs).then((s) => s !== null).catch(() => false);
  if (seen.size > 500) seen.clear();
  seen.set(abs, { there, at: Date.now() });
  return there;
}

/** The window's own terminals shown again (`own`), by pty id. */
const ownShown = new Set<string>();

export interface TerminalPaneProps {
  cwd: string;
  /** null = the user's login shell. */
  program: string | null;
  /** AI connection to run instead of `program` (the backend resolves its command, env and API key). */
  providerId?: string | null;
  /** Args for each (re)start. */
  getArgs?: () => string[] | Promise<string[]>;
  /** Change to kill and restart the process. */
  startKey?: number;
  /** On screen (fitted to its pane, drawing). */
  visible: boolean;
  /** Where the user is: takes the keyboard. Defaults to `visible`; with split panes a visible
   *  terminal in another pane isn't. */
  focus?: boolean;
  /** Process name used in the exit line. */
  name: string;
  /** The terminal it shows; null: it ended, or couldn't be started. */
  onPty?: (id: string | null) => void;
  /** It starts a program (the first time, and again after Enter): `onPty` says how that went. */
  onStart?: () => void;
  /** The program set the terminal's title ("" when it exits). */
  onTitle?: (title: string) => void;
  /** Called before restarting after an exit (e.g. to pick the session to resume). */
  beforeRestart?: () => Promise<void> | void;
  /** Map Shift+Enter to ESC CR (newline in claude's prompt). */
  shiftEnterNewline?: boolean;
  /** Track whether the program is working (AI agent tabs): key in the activity store. The tab's id. */
  activityId?: string;
  /** Only track it: no "finished" dot, badge or Dock bounce (a plain terminal tab). */
  activityQuiet?: boolean;
  /** Show a terminal that's already running (a phone started it) instead of starting one. It keeps
   *  the size it has (the phone's, which the phone shows it at): this view neither fits to its
   *  pane nor resizes it, it follows the size. Closing it leaves the program running; when the
   *  program exits there's nothing to restart. */
  attachId?: string;
  /** `attachId` is this window's own terminal (shown again after its page crashed): it's sized by this
   *  view, and ends when this view closes. */
  own?: boolean;
  /** The terminal is on another computer (Computers): its id. `cwd` is a path there, the program runs
   *  there. A pasted or dropped file is copied there; a printed path opens a read-only copy of that
   *  computer's file (`openComputerFile`), never this computer's file of that path. */
  computer?: string;
  /** Its name, for messages. */
  computerName?: string;
}

/** What xterm sends by itself, not the user: focus in / out, and answers to the program's queries
 *  (device attributes, cursor position, mode and colour reports). */
export function isTerminalReport(d: string): boolean {
  return /^\x1b\[(?:[IO]|[?>]?[\d;]*[cRn]|[\d;?]*\$y)$/.test(d) || /^\x1b[\]P]/.test(d);
}

export function TerminalPane({ cwd, program, providerId, getArgs, startKey = 0, visible, focus = visible, name, onPty, onStart, onTitle, beforeRestart, shiftEnterNewline, activityId, activityQuiet, attachId, own, computer, computerName }: TerminalPaneProps) {
  const host = useRef<HTMLDivElement>(null);
  const termRef = useRef<{ term: Terminal; fit: FitAddon } | null>(null);
  const ptyRef = useRef<string | null>(null);
  const exitedRef = useRef(false);
  const activity = useRef<ActivityDetector | null>(null);
  if (activityId && !activity.current) activity.current = new ActivityDetector(activityId, activityQuiet);
  useEffect(() => () => activity.current?.dispose(), []);
  /** The next start was requested with Enter after an exit. */
  const enterRestart = useRef(false);
  /** Keys typed while a paste on an SSH host is being decided: sent after it, in order. */
  const heldInput = useRef<string[] | null>(null);
  const [restartNonce, setRestartNonce] = useNonce();
  /** Set while this view shows somebody else's terminal: it follows the size. */
  const attachRef = useRef(own ? undefined : attachId);
  attachRef.current = own ? undefined : attachId;
  const canRestart = useRef(!attachId);
  canRestart.current = !attachId;
  // this computer's terminals, or another computer's (docs/remote-computers.md)
  const backend = useMemo(() => (computer ? remotePty(computer, computerName, activityId) : localPty), [computer, computerName, activityId]);
  const backendRef = useRef(backend);
  backendRef.current = backend;
  const remoteTab = !!computer;
  const where = computerName || "the other computer";
  const focusRef = useRef(focus);
  focusRef.current = focus;
  /** Set while the tab takes a size the terminal got from elsewhere (`follow`): xterm's onResize then
   *  sends nothing back (the host would take it for this screen's own size and drop the size to restore). */
  const following = useRef(false);
  /** Show the size the terminal has now (a `pty-resize` event, a snapshot). Never sent back. */
  const follow = (cols: number, rows: number) => {
    const t = termRef.current;
    if (!t) return;
    const c = Math.max(cols, 2), r = Math.max(rows, 2);
    if (c === t.term.cols && r === t.term.rows) return;
    following.current = true;
    try { t.term.resize(c, r); } finally { following.current = false; }
  };
  /** The user is at this screen (it opens, its pane changes, it gets focus, a key is typed): the
   *  terminal gets this screen's size, so it fills the pane even if another screen sized it before.
   *  A tab that started the terminal resizes itself (xterm's onResize sends it); a tab attached to
   *  another computer's terminal sends its fitted size and shows the size the event brings back. The
   *  host puts the previous size back when the other screen leaves (dispatch.rs `restore_size`). */
  const claimSize = () => {
    const t = termRef.current;
    const id = ptyRef.current;
    const b = backendRef.current;
    if (!t || !id || exitedRef.current) return;
    if (attachRef.current && !b.remote) return; // a terminal of this computer another tab started: follows it
    if (!host.current || host.current.offsetWidth === 0 || host.current.offsetHeight === 0) return;
    const d = t.fit.proposeDimensions();
    if (!d || !Number.isFinite(d.cols) || !Number.isFinite(d.rows) || d.cols < 2 || d.rows < 2) return;
    if (d.cols === t.term.cols && d.rows === t.term.rows) return;
    if (!attachRef.current) return void t.term.resize(d.cols, d.rows);
    // the view follows the pty-resize event (a read-only pairing is refused: it keeps following)
    void b.resize(id, d.cols, d.rows).catch(() => {});
  };
  /** A key that didn't reach the other computer is said once (until a key gets through again). */
  const writeFailed = useRef(false);
  const sendKeys = (id: string, data: string) => {
    const b = backendRef.current;
    void b.write(id, data).then(() => { writeFailed.current = false; }).catch((e) => {
      if (!b.remote || writeFailed.current) return;
      writeFailed.current = true;
      toast.error(`Keys didn't reach ${where}: ${errMsg(e)}`);
    });
  };
  // Latest callbacks without re-running effects.
  const cb = useRef({ getArgs, onPty, onStart, onTitle, beforeRestart, cwd });
  cb.current = { getArgs, onPty, onStart, onTitle, beforeRestart, cwd };

  // Colors follow the Appearance theme.
  useEffect(() => followTerminalTheme(() => termRef.current?.term), []);
  // No background of its own (Appearance → Terminal): it shows the region it sits in.
  const solid = !useTerminalPrefs((s) => s.appBackground);
  // Fonts follow the Appearance font settings.
  useEffect(() => onFontsChange((f) => {
    if (!termRef.current) return;
    Object.assign(termRef.current.term.options, terminalFont(f));
    try { if (!attachRef.current) termRef.current.fit.fit(); } catch { /* not attached yet */ }
  }), []);

  // Terminal instance lives for the component's lifetime.
  useEffect(() => {
    const term = new Terminal({
      ...terminalFont(),
      cursorBlink: true,
      cursorStyle: "block",
      scrollback: 10000,
      allowProposedApi: true,
      macOptionIsMeta: true,
      macOptionClickForcesSelection: true,
      rightClickSelectsWord: IS_MAC,
      drawBoldTextInBrightColors: false,
      allowTransparency: true,
      theme: currentTerminalTheme(),
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    // xterm activates a link whenever the press and the release land on it, even after a drag. Only a
    // click opens it: a drag selects text, in xterm or in a full-screen program (Claude Code) that gets the mouse.
    const press = { x: 0, y: 0 };
    const onPress = (e: MouseEvent) => { press.x = e.clientX; press.y = e.clientY; };
    host.current!.addEventListener("mousedown", onPress, true);
    const isClick = (e: MouseEvent) => !term.hasSelection() && Math.abs(e.clientX - press.x) < 4 && Math.abs(e.clientY - press.y) < 4;
    term.options.linkHandler = {
      activate(e, uri) {
        if (isClick(e) && /^https?:\/\//i.test(uri)) void openUrl(uri).catch(() => {});
      },
    };
    term.loadAddon(new WebLinksAddon((e, uri) => { if (isClick(e)) void openUrl(uri).catch(() => {}); }));
    loadUnicode(term);
    term.open(host.current!);
    enableGpu(term);
    termRef.current = { term, fit };
    // the visible rows, for text DevCat types by itself (a linked review's notes)
    const screenGone = activityId ? setScreen(activityId, () => {
      const buf = term.buffer.active;
      const rows = Array.from({ length: term.rows }, (_, y) => {
        const line = buf.getLine(buf.baseY + y);
        return rowOf(Array.from({ length: line?.length ?? 0 }, (_, x) => {
          const c = line!.getCell(x);
          if (!c || c.getWidth() === 0) return { ch: "", inverse: false, hint: false }; // the second half of a wide one
          const fg = c.getFgColor();
          const hint = !!c.isDim() || (c.isFgRGB() ? isGrey(fg) : !!c.isFgPalette() && (fg === 8 || (fg >= 236 && fg <= 251)));
          return { ch: c.getChars() || " ", inverse: !!c.isInverse(), hint };
        }));
      });
      return { text: rows.map((r) => r.text.trimEnd()).join("\n"), typed: rows.map((r) => r.typed.trimEnd()).join("\n") };
    }) : null;

    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      // App shortcuts (⌥⇧⌘1/2/3 view switch, ⌥⇧⌘T terminal) belong to the app.
      if (e.altKey && e.shiftKey && (e.metaKey || e.ctrlKey) && /^(Digit\d|KeyT)$/.test(e.code)) return false;
      // ⌥⇧⌘ + \ - arrows: split / move between panes (window-level shortcuts of the workspace).
      if (paneKey(e)) return false;
      // ⌘/Ctrl + = / - / 0: terminal font size (every terminal; same setting as Appearance → Fonts).
      if (terminalZoomKey(e)) return false;
      if (terminalEditKey(term, e)) return false;
      // Ctrl+V / Alt+V on an SSH host: the image paste keys of Claude Code and friends. The host
      // can't see this computer's clipboard, so copy the image there and type its path instead.
      // (On Windows Ctrl+V is a plain paste, handled above; an image-only clipboard comes through onPaste.)
      if (!remoteTab && isRemote(cb.current.cwd) && e.code === "KeyV" && !e.metaKey && !e.shiftKey && e.ctrlKey !== e.altKey) {
        e.preventDefault();
        void pasteRemoteImage(null, e.ctrlKey ? "\x16" : "\x1bv");
        return false;
      }
      // Ctrl+V / Alt+V in a terminal on another computer: Claude Code there would read *its* clipboard
      // for an image (not this one's), so the key isn't sent. This computer's clipboard (an image, or a
      // copied file) is copied there and its path typed instead; with neither, the key goes on as typed.
      // Text paste (Ctrl+Shift+V, ⌘V, the menu) is as always.
      if (remoteTab && e.code === "KeyV" && !e.metaKey && !e.shiftKey && e.ctrlKey !== e.altKey) {
        e.preventDefault();
        void sendToComputer(null, e.ctrlKey ? "\x16" : "\x1bv");
        return false;
      }
      // Shift+Enter → newline in claude's prompt (same as iTerm2 after /terminal-setup).
      if (shiftEnterNewline && e.key === "Enter" && e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        if (ptyRef.current) {
          claimSize();
          sendKeys(ptyRef.current, "\x1b\r");
        }
        return false;
      }
      // Other ⌘ combos are app shortcuts (⌘W, ⌘T, …).
      if (IS_MAC && e.metaKey) return false;
      return true;
    });

    // ⌘V / Ctrl+Shift+V (and Ctrl+V on Windows) with only an image on the clipboard, on an SSH host: same as above.
    const onPaste = (e: ClipboardEvent) => {
      if (!e.clipboardData || e.clipboardData.types.includes("text/plain")) return;
      if (!remoteTab && !isRemote(cb.current.cwd)) return;
      const img = [...e.clipboardData.files].find((f) => f.type.startsWith("image/"));
      if (!img) return;
      e.preventDefault();
      e.stopPropagation();
      // the image is on this computer's clipboard; the program runs on another one: copy it there
      if (remoteTab) return void sendToComputer([img]);
      void fileToBase64(img).then((data) => pasteRemoteImage({ data, name: img.name || "pasted.png" }, null));
    };
    const hostEl = host.current!;
    hostEl.addEventListener("paste", onPaste, true);
    const offCopy = copyOnSelect(term, hostEl);
    // Claude Code copies its own selections with OSC 52 (it has the mouse, so xterm selects nothing).
    const offOsc52 = programCopy(term);
    // Right-click: DevCat's Copy / Paste menu. The webview's own menu can't copy xterm's selection
    // (it isn't a page selection), so its Copy was always greyed out.
    const onMenu = (e: MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
      menu.show(e, terminalMenu(term));
    };
    hostEl.addEventListener("contextmenu", onMenu, true);
    // Ctrl+drag (a link, or a full-screen program that has the mouse) can start the webview's own drag. Its drag
    // image is painted over the GPU canvas, which only repaints rows whose text changes, so the boxes stay behind.
    // Nothing in a terminal is meant to be dragged out: xterm selects with its own mouse handling.
    const onDragStart = (e: DragEvent) => e.preventDefault();
    hostEl.addEventListener("dragstart", onDragStart, true);

    // File paths (src/foo.ts:12) → file preview tab (.html renders there); ⌘/Ctrl+click → the default app.
    const open = async (ev: MouseEvent, path: string) => {
      if (!isClick(ev)) return;
      // a path printed on the other computer: its file, fetched from there (the other computer checks it)
      if (computer) return void openComputerFile(computer, where, path.startsWith("~") ? path : resolvePath(cb.current.cwd, path));
      const abs = resolvePath(cb.current.cwd, path);
      // the default app only for a file on this computer: not an SSH host's, not an unexpanded ~/…
      const local = !isRemote(cb.current.cwd) && !abs.startsWith("~");
      if (local && !(await fileThere(abs))) {
        toast.error(`File not found: ${path}`);
        return;
      }
      if ((IS_MAC ? ev.metaKey : ev.ctrlKey) && local) void openExternally(abs);
      else openFile(cb.current.cwd, path);
    };
    const links = term.registerLinkProvider({
      provideLinks(y, done) {
        const { line, at, keys } = logicalLine(term, y);
        const out: ILink[] = [];
        const taken: [number, number][] = [];
        PATH_RE.lastIndex = 0;
        let m: RegExpExecArray | null;
        while ((m = PATH_RE.exec(line))) {
          const [, pre, path, ext] = m;
          if (!/[\\/]/.test(path) && !CODE_EXT.has(ext.toLowerCase())) continue;
          // drive letters and backslashes are Windows paths (elsewhere `logs\nreport.txt` is an escape);
          // in a remote tab the other computer's kind of path (its `cwd` tells)
          const winPaths = remoteTab ? /^[A-Za-z]:[\\/]/.test(cb.current.cwd) : IS_WIN;
          if (!winPaths && /\\|^[A-Za-z]:/.test(path)) continue;
          const start = m.index + pre.length;
          const text = m[0].slice(pre.length);
          taken.push([start, start + text.length]);
          const range = { start: at(start), end: at(start + text.length - 1) };
          if (range.end.y < y || range.start.y > y) continue;
          out.push({ range, text, decorations: { underline: true, pointerCursor: true }, activate: (ev) => void open(ev, path) });
        }
        // Names with spaces: only on this computer, where it's quick to check the file is there.
        const cwd = cb.current.cwd;
        const names = isRemote(cwd) || remoteTab ? [] : nameCandidates(line, keys).filter(({ start, text }) => {
          const range = { start: at(start), end: at(start + text.length - 1) };
          return range.end.y >= y && range.start.y <= y && !taken.some(([a, b]) => start < b && a < start + text.length);
        });
        if (!names.length) return done(out.length ? out : undefined);
        void Promise.all(names.map(({ text }) => fileThere(resolvePath(cwd, text)))).then((there) => {
          names.forEach(({ start, text }, i) => {
            if (!there[i]) return;
            const range = { start: at(start), end: at(start + text.length - 1) };
            out.push({ range, text, decorations: { underline: true, pointerCursor: true }, activate: (ev) => void open(ev, text) });
          });
          done(out.length ? out : undefined);
        });
      },
    });

    const title = term.onTitleChange((t) => {
      activity.current?.title(t);
      cb.current.onTitle?.(t);
    });
    const bell = term.onBell(() => activity.current?.bell());
    const input = term.onData((d) => {
      activity.current?.input(d);
      if (exitedRef.current) {
        if (d === "\r" && canRestart.current) {
          enterRestart.current = true;
          setRestartNonce();
        }
        return;
      }
      if (heldInput.current) return void heldInput.current.push(d);
      if (ptyRef.current) {
        // a key or a paste is the user at this screen; a focus report or an answer to the program is not
        if (!isTerminalReport(d)) { claimSize(); if (activityId) noteTyping(activityId); }
        sendKeys(ptyRef.current, d);
      }
    });
    const resize = term.onResize(({ cols, rows }) => {
      activity.current?.resize();
      // an attached terminal has the size of whoever opened it: it follows it, never sets it
      if (ptyRef.current && !attachRef.current && !following.current) void backendRef.current.resize(ptyRef.current, cols, rows).catch(() => {});
    });
    const ro = new ResizeObserver(() => {
      if (!attachRef.current && host.current && host.current.offsetWidth > 0 && host.current.offsetHeight > 0) {
        try { fit.fit(); } catch { /* not attached yet */ }
      } else claimSize();
    });
    // focus in the terminal (a click, the window coming back): the user is here
    const onFocus = () => claimSize();
    term.textarea?.addEventListener("focus", onFocus);
    ro.observe(host.current!);
    return () => {
      ro.disconnect();
      term.textarea?.removeEventListener("focus", onFocus);
      hostEl.removeEventListener("paste", onPaste, true);
      offCopy();
      offOsc52();
      hostEl.removeEventListener("contextmenu", onMenu, true);
      hostEl.removeEventListener("dragstart", onDragStart, true);
      hostEl.removeEventListener("mousedown", onPress, true);
      links.dispose();
      input.dispose();
      title.dispose();
      bell.dispose();
      resize.dispose();
      screenGone?.();
      term.dispose();
      termRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Process lifecycle: (re)start on startKey / restart after exit; close on unmount.
  useEffect(() => {
    const t = termRef.current;
    if (!t) return;
    const b = backendRef.current;
    let cancelled = false;
    let off: (() => void) | null = null;
    let offSize: (() => void) | null = null;
    let myId: string | null = null;
    const isRestart = enterRestart.current;
    enterRestart.current = false;
    exitedRef.current = false;
    // what this tab has of the output, told to the backend (another computer's: not needed)
    const acksFor = (id: string) => (b.ack ? new OutputAcks((end) => void b.ack!(id, end).catch(() => {})) : null);
    // and whether the page is hidden
    const followPage = (id: string) => (b.hidden ? followHidden(document, (h) => b.hidden!(id, h)) : null);
    let unfollow: (() => void) | null = null;
    const write = (acks: OutputAcks | null, bytes: Uint8Array, end?: number) => {
      t.term.write(bytes, () => acks?.drawn(bytes.length));
      acks?.received(bytes.length, end);
    };
    if (attachId) {
      if (own) ownShown.add(attachId);
      const acks = acksFor(attachId);
      unfollow = followPage(attachId);
      // Show a running terminal: subscribe first (output is held), then take its screen so far and
      // play what came after it, so nothing is lost or doubled.
      (async () => {
        await b.ready();
        if (cancelled) return;
        let held: [Uint8Array, number | undefined][] | null = [];
        // the snapshot's end offset: a chunk that ends at or before it is already in the snapshot
        let last = -1;
        const show = (bytes: Uint8Array, end?: number) => {
          write(acks, bytes, end);
          activity.current?.output(bytes.length);
          if (end !== undefined) last = Math.max(last, end);
        };
        const endLine = () => t.term.write(`${RESET_MODES}\r\n\x1b[2m[${name} ended]\x1b[0m\r\n`);
        // Another computer's terminal: the link can drop, and the owner resizes it. After a lost
        // connection (or falling behind) the screen is fetched again and only what was missed is played.
        let lost = false;
        // a size from the owner that arrived while the snapshot was on its way: applied after it
        let pendingSize: [number, number] | null = null;
        const applyPending = () => {
          if (pendingSize) follow(pendingSize[0], pendingSize[1]);
          pendingSize = null;
        };
        const resync = async (note: string | null) => {
          if (held || ptyRef.current !== attachId) return;
          held = [];
          try {
            const a = await b.attach(attachId, { redraw: true });
            if (cancelled || ptyRef.current !== attachId) return;
            t.term.resize(Math.max(a.info.cols, 2), Math.max(a.info.rows, 2));
            const snap = b64ToBytes(a.data);
            const tail = missedTail(snap, a.end, last);
            if (tail) t.term.write(tail);
            else { t.term.reset(); t.term.write(snap); }
            last = a.end;
            for (const [bytes, end] of held ?? []) if (end === undefined || end > last) show(bytes, end);
            applyPending();
            if (note) t.term.write(`\r\n\x1b[2m${note}\x1b[0m\r\n`);
            claimSize();
          } catch (e) {
            if (cancelled || ptyRef.current !== attachId) return;
            if (/is closed/.test(errMsg(e))) endLine();
            else t.term.write(`\r\n\x1b[2m[couldn't show ${name} again: ${errMsg(e).replace(/\n/g, "\r\n")}]\x1b[0m\r\n`);
          } finally {
            held = null;
          }
        };
        off = b.subscribe(
          attachId,
          (bytes, end) => {
            if (held) held.push([bytes, end]);
            else if (end === undefined || end > last) show(bytes, end);
          },
          () => {
            activity.current?.exit();
            ptyRef.current = null;
            exitedRef.current = true;
            cb.current.onPty?.(null);
            cb.current.onTitle?.("");
            // while the snapshot is still pending, the line is printed after it
            if (!held) endLine();
          },
          b.remote ? (e, detail) => {
            if (ptyRef.current !== attachId) return;
            if (e === "lost") {
              if (!lost) t.term.write(`\r\n\x1b[2m[connection to ${where} lost, reconnecting…]\x1b[0m\r\n`);
              lost = true;
            } else if (e === "back") {
              lost = false;
              void resync(`[reconnected to ${where}]`);
            } else if (e === "lagged") {
              void resync(null);
            } else {
              lost = false;
              ptyRef.current = null;
              exitedRef.current = true;
              cb.current.onPty?.(null);
              t.term.write(`\r\n\x1b[2m[${detail === FORGOTTEN ? `this computer forgot ${where}` : `${where} removed this computer${detail ? `: ${detail.replace(/\n/g, " ")}` : ""}`}. Pair it again under Computers.]\x1b[0m\r\n`);
            }
          } : undefined,
          b.remote ? (cols, rows) => { if (held) pendingSize = [cols, rows]; else follow(cols, rows); } : undefined,
        );
        try {
          // the whole screen so far is shown: the program draws it again after (`redraw`)
          const a = await b.attach(attachId, { redraw: b.remote || !!own });
          if (cancelled) return;
          t.term.resize(Math.max(a.info.cols, 2), Math.max(a.info.rows, 2));
          t.term.write(b64ToBytes(a.data));
          last = a.end;
          acks?.start(a.end);
          for (const [bytes, end] of held ?? []) if (end === undefined || end > last) show(bytes, end);
          held = null;
          applyPending();
          // it ended while the snapshot was on its way: show the end, don't claim a live pty
          if (exitedRef.current) { endLine(); return; }
          ptyRef.current = attachId;
          cb.current.onPty?.(attachId);
          claimSize();
          // a terminal of this computer: follow the size its owner gives it
          if (!b.remote) {
            offSize = await listen<{ id: string; cols: number; rows: number }>("pty-resize", (e) => {
              if (e.payload.id === attachId) follow(e.payload.cols, e.payload.rows);
            }).catch(() => null);
            if (cancelled) offSize?.();
          }
        } catch (e) {
          if (cancelled) return;
          exitedRef.current = true;
          t.term.write(`\r\n\x1b[2m[${name} already ended: ${errMsg(e).replace(/\n/g, "\r\n")}]\x1b[0m\r\n`);
        }
      })();
      // Leaving only stops showing it: the program belongs to the phone's session. On another
      // computer it is detached there too (it gets its size back), or ended if the user closed the
      // tab and said so (`endOnClose`).
      return () => {
        cancelled = true;
        off?.();
        offSize?.();
        unfollow?.();
        if (b.remote) void b.detach?.(attachId);
        else if (own) {
          // (React's development mode unmounts and mounts again at once: that isn't closing it)
          ownShown.delete(attachId);
          window.setTimeout(() => { if (!ownShown.has(attachId)) void b.close(attachId).catch(() => {}); });
        } else void b.ack?.(attachId, null).catch(() => {});
        if (ptyRef.current === attachId) {
          ptyRef.current = null;
          cb.current.onPty?.(null);
        }
      };
    }
    cb.current.onStart?.();
    (async () => {
      if (isRestart) await cb.current.beforeRestart?.();
      await b.ready();
      if (cancelled) return;
      try { t.fit.fit(); } catch { /* hidden */ }
      try {
        const args = (await cb.current.getArgs?.()) ?? [];
        if (cancelled) return;
        const id = await b.open(cb.current.cwd, program, args, t.term.cols || 80, t.term.rows || 24, providerId);
        if (cancelled) {
          // (on another computer: ended if the user closed the tab, else it keeps running there)
          void b.close(id).catch(() => {});
          return;
        }
        myId = id;
        ptyRef.current = id;
        cb.current.onPty?.(id);
        // Output counted by the other side (`end`): what this tab has shown, so a re-attach after
        // the connection was lost (or this tab fell behind) shows only what it missed.
        let shown = -1;
        // while the screen is being fetched again, output is held and played after it
        let held: [Uint8Array, number | undefined][] | null = null;
        let lost = false;
        const acks = acksFor(id);
        acks?.start(0);
        unfollow = followPage(id);
        const show = (bytes: Uint8Array, end?: number) => {
          write(acks, bytes, end);
          activity.current?.output(bytes.length);
          if (end !== undefined) shown = Math.max(shown, end);
        };
        const ended = (line: string) => {
          activity.current?.exit();
          ptyRef.current = null;
          exitedRef.current = true;
          cb.current.onPty?.(null);
          cb.current.onTitle?.("");
          t.term.write(`${RESET_MODES}\r\n\x1b[2m${line}\x1b[0m\r\n`);
        };
        const resync = async (note: string | null) => {
          if (held || ptyRef.current !== id) return;
          held = [];
          try {
            const a = await b.attach(id, { redraw: true });
            if (cancelled || ptyRef.current !== id) return;
            const snap = b64ToBytes(a.data);
            const tail = missedTail(snap, a.end, shown);
            if (tail) t.term.write(tail);
            else { t.term.reset(); t.term.write(snap); }
            shown = a.end;
            for (const [bytes, end] of held ?? []) if (end === undefined || end > shown) show(bytes, end);
            if (note) t.term.write(`\r\n\x1b[2m${note}\x1b[0m\r\n`);
            void b.resize(id, t.term.cols, t.term.rows).catch(() => {});
          } catch (e) {
            if (cancelled || ptyRef.current !== id) return;
            if (/is closed/.test(errMsg(e))) ended(`[${name} ended while disconnected — press Enter to restart]`);
            else t.term.write(`\r\n\x1b[2m[couldn't show ${name} again: ${errMsg(e).replace(/\n/g, "\r\n")}]\x1b[0m\r\n`);
          } finally {
            held = null;
          }
        };
        off = b.subscribe(
          id,
          (bytes, end) => { if (held) held.push([bytes, end]); else show(bytes, end); },
          (code) => {
            if (ptyRef.current !== id) return;
            ended(`[${name} exited${code ? ` with code ${code}` : ""} — press Enter to restart]`);
          },
          b.remote ? (e, detail) => {
            if (ptyRef.current !== id) return;
            if (e === "lost") {
              if (!lost) t.term.write(`\r\n\x1b[2m[connection to ${where} lost, reconnecting…]\x1b[0m\r\n`);
              lost = true;
            } else if (e === "back") {
              lost = false;
              void resync(`[reconnected to ${where}]`);
            } else if (e === "lagged") {
              void resync(null);
            } else {
              // unpaired on the other computer: nothing more is tried
              lost = false;
              ptyRef.current = null;
              exitedRef.current = true;
              cb.current.onPty?.(null);
              t.term.write(`\r\n\x1b[2m[${detail === FORGOTTEN ? `this computer forgot ${where}` : `${where} removed this computer${detail ? `: ${detail.replace(/\n/g, " ")}` : ""}`}. Pair it again under Computers.]\x1b[0m\r\n`);
            }
          } : undefined,
          // another screen (an attached PC tab, the phone) gave it a size: show it, send nothing back
          b.remote ? (cols, rows) => follow(cols, rows) : undefined,
        );
        if (!b.remote) {
          const un = await listen<{ id: string; cols: number; rows: number }>("pty-resize", (e) => {
            if (e.payload.id === id) follow(e.payload.cols, e.payload.rows);
          }).catch(() => null);
          if (cancelled) un?.(); else offSize = un;
        }
        if (focusRef.current) t.term.focus();
      } catch (e) {
        if (cancelled) return;
        exitedRef.current = true;
        // (else its tab counts as "still starting" for good)
        cb.current.onPty?.(null);
        t.term.write(`\r\n\x1b[31mCould not start ${name}: ${errMsg(e).replace(/\n/g, "\r\n")}\x1b[0m\r\n\x1b[2m[press Enter to retry]\x1b[0m\r\n`);
      }
    })();
    return () => {
      cancelled = true;
      off?.();
      offSize?.();
      unfollow?.();
      if (myId) {
        void b.close(myId).catch(() => {});
        if (ptyRef.current === myId) {
          ptyRef.current = null;
          cb.current.onPty?.(null);
        }
      }
      // Separator between runs in the scrollback.
      if (termRef.current) termRef.current.term.write("\r\n");
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [startKey, restartNonce, program, providerId, attachId, computer]);

  // Fit when shown; focus when it's where the user is.
  useEffect(() => {
    const t = termRef.current;
    // Hidden terminals, and those of panes the user left, must not keep keyboard focus.
    if (!visible || !focus) t?.term.blur();
    if (!visible) return;
    requestAnimationFrame(() => {
      try { if (!attachRef.current) t?.fit.fit(); } catch { /* ignore */ }
      if (focus) {
        t?.term.focus();
        claimSize();
      }
    });
  }, [visible, focus]);

  const menu = useContextMenu();
  const terminalMenu = (term: Terminal): MenuItem[] => {
    const sel = term.getSelection();
    // A full-screen program (Claude Code, tmux, vim) gets the mouse, so a plain drag selects in the program,
    // which copies with OSC 52 itself; Shift (⌥ on macOS) + drag selects in the terminal instead.
    const programMouse = term.modes.mouseTrackingMode !== "none";
    return [
      { label: "Copy", shortcut: EDIT_KEYS.copy, disabled: !sel, onClick: () => { copyText(sel); term.focus(); } },
      { label: "Paste", shortcut: EDIT_KEYS.paste, disabled: !ptyRef.current, onClick: () => void pasteFromMenu(term) },
      ...(!sel && programMouse ? [{ label: `${IS_MAC ? "⌥" : "Shift"}+drag selects text here`, disabled: true, onClick: () => {} }] : []),
      "separator",
      { label: "Select all", shortcut: EDIT_KEYS.selectAll, onClick: () => { term.selectAll(); term.focus(); } },
      { label: "Clear", shortcut: EDIT_KEYS.clear, onClick: () => { term.clear(); term.focus(); } },
    ];
  };
  /** Paste from the menu: the clipboard's text, or on an SSH host an image-only clipboard, copied there. */
  const pasteFromMenu = async (term: Terminal) => {
    term.focus();
    const text = await clipboardText();
    if (text) term.paste(text);
    else if (remoteTab) await sendToComputer(null, null);
    else if (isRemote(cb.current.cwd)) await pasteRemoteImage(null, null);
  };

  /** What's being pasted / copied to the host right now, shown in the corner so a key press is seen to have registered. */
  const [busy, setBusy] = useState<string | null>(null);

  /** Type file paths into the terminal. When the program asked for bracketed paste (Claude Code, a
   *  shell), each goes in as a paste of its own, like a file dropped on iTerm2: Claude Code then
   *  shows a pasted image as `[Image #1]` instead of its path. */
  const typePaths = async (id: string, paths: string[]) => {
    if (!termRef.current?.term.modes.bracketedPasteMode) {
      await backendRef.current.write(id, paths.map(shellQuote).join(" ") + " ");
      return;
    }
    for (const p of paths) await backendRef.current.write(id, `\x1b[200~${shellQuote(p)}\x1b[201~ `);
  };

  /** Copy an image to the SSH host and type its path; without one, send `fallback` (the key as
   *  typed). `img` null = the OS clipboard's image. */
  const pasteRemoteImage = async (img: { data: string; name: string } | null, fallback: string | null) => {
    const id = ptyRef.current;
    if (!id) return;
    setBusy(`Pasting image to ${remoteHost(cb.current.cwd)}…`);
    heldInput.current ??= [];
    try {
      const path = await api.remotePasteImage(cb.current.cwd, img?.data, img?.name);
      if (path) await typePaths(id, [path]);
      else if (fallback) await backendRef.current.write(id, fallback);
    } catch (err) {
      toast.error(`Couldn't paste the image: ${errMsg(err)}`);
      if (fallback) await backendRef.current.write(id, fallback).catch(() => {});
    } finally {
      setBusy(null);
      const held = heldInput.current?.join("") ?? "";
      heldInput.current = null;
      if (held) await backendRef.current.write(id, held).catch(() => {});
    }
  };

  /** Terminal on another computer: copy files of this one (`files`; null = the clipboard: an image or
   *  copied files, read in Rust) into its paste folder and type their paths there, as a local paste
   *  types a local path. With nothing on the clipboard, `fallback` is sent as typed. A file that fails
   *  is reported and the others still go; a refusal (a read-only pairing, a lost connection) is printed
   *  in the tab. */
  const sendToComputer = async (files: Source[] | null, fallback: string | null = null) => {
    const id = ptyRef.current;
    const computerId = computer;
    if (!id || !computerId) return;
    heldInput.current ??= [];
    const paths: string[] = [];
    const errors: string[] = [];
    try {
      let list: Source[];
      if (files) list = files;
      else {
        const clip = await computersApi.clipboard().catch(() => null);
        list = [];
        if (clip?.kind === "image") list = [bytesSource(clip.name || "pasted.png", clip.data)];
        else if (clip?.kind === "files") {
          for (const p of clip.paths) {
            try { list.push(await localPathSource(computersApi.readLocal, p)); } catch (err) { errors.push(`${p}: ${callError(err)}`); }
          }
        }
        if (!list.length && !errors.length) {
          if (fallback) await backendRef.current.write(id, fallback).catch(() => {});
          else toast.info("There is no image or file on the clipboard");
          return;
        }
      }
      const call = <T,>(cmd: string, args?: Record<string, unknown>) => computersApi.call<T>(computerId, cmd, args);
      for (const [i, f] of list.entries()) {
        const label = list.length > 1 ? `${f.name} (${i + 1}/${list.length})` : f.name || "the file";
        setBusy(`Copying ${label} to ${where}…`);
        try {
          paths.push(await uploadToComputer(call, f, f.name || "pasted.png", (done, total) => setBusy(`Copying ${label} to ${where}… ${total ? Math.round((done / total) * 100) : 100}%`)));
        } catch (err) {
          errors.push(`${f.name || "file"}: ${callError(err)}`);
        }
      }
    } finally {
      setBusy(null);
      // what went across is typed even if another file failed
      if (paths.length) await typePaths(id, paths).catch(() => {});
      if (errors.length) {
        const msg = errors.join("; ");
        termRef.current?.term.write(`\r\n\x1b[31mCouldn't copy to ${where}: ${msg.replace(/\n/g, " ")}\x1b[0m\r\n`);
        toast.error(`Couldn't copy to ${where}: ${msg}`);
      }
      const held = heldInput.current?.join("") ?? "";
      heldInput.current = null;
      if (held) await backendRef.current.write(id, held).catch(() => {});
    }
  };

  // Drop files on the terminal to type their paths (like iTerm2 / Windows Terminal): Claude Code
  // and other CLIs then read them, images included. On an SSH host they're copied there first.
  const [dropping, setDropping] = useState(false);
  const onDrop = async (e: React.DragEvent) => {
    if (!isFileDrag(e.dataTransfer)) return;
    e.preventDefault();
    setDropping(false);
    // the files are on this computer; the program runs on another one (AGENTS.md: files land on the wrong
    // machine): they are copied there first. Files dragged from DevCat's own tree arrive as paths, not bytes:
    // this computer reads them (`computers_read_local`: plain local files only, up to its size limit).
    if (remoteTab) {
      const files: Source[] = [...e.dataTransfer.files];
      // only a drag that began in DevCat's own Files tree carries the token: nothing else may name local files
      const paths = files.length ? [] : treeDragPaths(e.dataTransfer);
      if (paths.length) {
        try {
          for (const p of paths) files.push(await localPathSource(computersApi.readLocal, p));
        } catch (err) {
          return void toast.error(`Couldn't copy to ${where}: ${callError(err)}`);
        }
      }
      if (files.length) void sendToComputer(files);
      else toast.info(`Drag files from your system's file manager to copy them to ${where}`);
      return;
    }
    const id = ptyRef.current;
    if (!id) return;
    try {
      let paths = await droppedPaths(e.dataTransfer, "terminal");
      if (paths.length && isRemote(cb.current.cwd)) {
        setBusy(`Copying ${paths.length === 1 ? "the file" : `${paths.length} files`} to ${remoteHost(cb.current.cwd)}…`);
        try { paths = await api.remoteStageFiles(cb.current.cwd, paths); } finally { setBusy(null); }
      }
      if (paths.length) await typePaths(id, paths);
      termRef.current?.term.focus();
    } catch (err) {
      termRef.current?.term.write(`\r\n\x1b[31mCouldn't drop the file: ${errMsg(err)}\x1b[0m\r\n`);
    }
  };

  return (
    <div className={clsx("relative h-full w-full px-2 pt-1.5 pb-1", solid && "solid bg-panel")} onMouseDown={() => termRef.current?.term.focus()}
      onDragOver={(e) => { if (isFileDrag(e.dataTransfer)) { e.preventDefault(); e.dataTransfer.dropEffect = "copy"; setDropping(true); } }}
      onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node)) setDropping(false); }}
      onDrop={(e) => void onDrop(e)}>
      <div ref={host} className="h-full w-full" />
      {menu.element}
      {dropping && (
        <div className="pointer-events-none absolute inset-2 flex items-center justify-center rounded-lg border-2 border-dashed border-accent/60 bg-app/70 text-[13px] text-fg">
          {remoteTab ? `Drop to copy the files to ${where} and type their paths` : isRemote(cwd) ? `Drop to copy the files to ${remoteHost(cwd)} and type their paths` : "Drop to type the file's path into the terminal"}
        </div>
      )}
      {busy && (
        <div className="pointer-events-none absolute right-3 bottom-2 flex items-center gap-1.5 rounded-md border border-line bg-panel/95 px-2 py-1 text-[12px] text-fg shadow-sm">
          <Spinner className="size-3.5" />
          {busy}
        </div>
      )}
    </div>
  );
}

/** Row `y` (1-based) with the rows the terminal wrapped it onto, so a long path is one link; `at`
 *  maps an index in `line` to its cell, read cell by cell so wide characters (CJK, emoji) don't shift links. */
function logicalLine(term: Terminal, y: number): { line: string; at: (i: number) => { x: number; y: number }; keys: string[] } {
  const buf = term.buffer.active;
  let first = y - 1;
  while (first > 0 && y - 1 - first < 20 && buf.getLine(first)?.isWrapped) first--;
  let last = y - 1;
  while (last - first < 40 && buf.getLine(last + 1)?.isWrapped) last++;
  let line = "";
  const cells: { x: number; y: number }[] = [];
  // each character's foreground color ("" for the default one)
  const keys: string[] = [];
  const cell = buf.getNullCell();
  for (let r = first; r <= last; r++) {
    const row = buf.getLine(r);
    if (!row) break;
    for (let x = 0; x < row.length; x++) {
      row.getCell(x, cell);
      if (cell.getWidth() === 0) continue; // the second half of a wide character
      const ch = cell.getChars() || " ";
      const key = cell.isFgDefault() ? "" : `${cell.getFgColorMode()}:${cell.getFgColor()}`;
      for (let k = 0; k < ch.length; k++) {
        cells.push({ x: x + 1, y: r + 1 });
        keys.push(key);
      }
      line += ch;
    }
  }
  return { line, at: (i) => cells[Math.min(i, cells.length - 1)], keys };
}

function fileToBase64(f: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, ""));
    r.onerror = () => reject(r.error);
    r.readAsDataURL(f);
  });
}

function useNonce(): [number, () => void] {
  const [n, setN] = useState(0);
  return [n, () => setN((x) => x + 1)];
}
