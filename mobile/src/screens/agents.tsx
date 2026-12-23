// A live terminal with a key row, new chats, session history and readable transcripts. The lists
// are in chats.tsx (Chats tab) and terminals.tsx (Terminal tab).
import { loadUnicode } from "../../../src/lib/xtermUnicode";
import { Terminal as XTerm } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import clsx from "clsx";
import { Bot, ChevronDown, ChevronUp, ChevronsDown, Copy, FolderOpen, History, ImagePlus, Keyboard, MoreVertical, Send, Square } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ClipboardEvent } from "react";
import { onEvent } from "../lib/rpc";
import { host, nav, toast, toastErr, top, useApp, useKept } from "../lib/store";
import { copyText, uploadPasteImage } from "../lib/transfer";
import { connectionFor, KIND_LABEL } from "../../../src/features/claude/history";
import type { AgentStatus, AiConversation, AiProvider, AiSession, AiSessions, ClaudeProject, PtyInfo, SessionMeta } from "../lib/types";
import { Btn, Confirm, Empty, ErrorBox, Field, Input, Item, Loading, OfflineNote, Screen, Section, Seg, Sheet, Spinner, TextArea, ago, folderName, useLoad, useResize } from "../ui";
import { useFocus, useInFocus } from "../lib/focus";
import { claudeAsTerminal, type AgentChoice } from "./chats";
import { termTheme, useTheme } from "../lib/theme";
import { ResumeSheet } from "./claudechat";
import { Markdown } from "./files";


function b64ToBytes(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

/** A terminal this phone started: "phone:<this phone's name>". An older computer also gave "phone:<its own name>"
 *  to the terminals another computer started; those are not this phone's. */
const fromPhone = (t: PtyInfo, own: string | undefined) => !!own && t.origin === `phone:${own}`;
/** The device that started a terminal (a phone, or another computer's DevCat: "computer:"), or "" for the computer's window. */
const startedFrom = (t: PtyInfo) => /^(phone|computer):/.exec(t.origin) ? t.origin.replace(/^(phone|computer):/, "") || "a device" : "";
/** The smallest text a terminal of another size is shrunk to; below it, it scrolls sideways. */
const MIN_FONT = 5;
/** The project folder: where Claude says it works (hooks), else where the terminal started. */
const cwdOf = (t: PtyInfo | undefined, a: AgentStatus | undefined) => a?.cwd || t?.cwd || "";
// ------------------------------------------------------------------ terminal

// the ones that answer a menu or stop a program first: they're on screen without scrolling the row
const KEYS: [string, string][] = [["↑", "\x1b[A"], ["↓", "\x1b[B"], ["⏎", "\r"], ["^C", "\x03"], ["Esc", "\x1b"], ["Tab", "\t"], ["⇧Tab", "\x1b[Z"], ["←", "\x1b[D"], ["→", "\x1b[C"], ["1", "1"], ["2", "2"], ["3", "3"]];
const FONT = "\"JetBrains Mono\", \"SF Mono\", Menlo, monospace";
/** Width of one character cell per px of font size (monospace). */
const CELL = 0.602;

/** Columns and rows that fill `el` at `fontSize`. */
function phoneSize(el: HTMLElement, fontSize: number): { cols: number; rows: number } {
  return {
    cols: Math.max(30, Math.floor((el.clientWidth - 8) / (fontSize * CELL))),
    rows: Math.max(12, Math.floor((el.clientHeight - 8) / (fontSize * 1.1 * 1.17))),
  };
}

/** Columns and rows for a new terminal at the default text size on this screen. */
export function termSize(): { cols: number; rows: number } {
  return {
    cols: Math.max(30, Math.floor((window.innerWidth - 24) / (11 * CELL))),
    rows: Math.max(16, Math.floor((window.innerHeight - 260) / (11 * 1.1 * 1.17))),
  };
}

/** Let the terminal take typing (and show the keyboard) or not. */
function setKeys(t: XTerm, on: boolean) {
  const ta = t.textarea;
  if (!ta) return;
  ta.readOnly = !on;
  ta.inputMode = on ? "text" : "none";
  if (on) t.focus(); else ta.blur();
}

/** A numbered menu on screen (Claude Code's "❯ 1. Yes  2. No …"): the options, or none. */
type Choice = { n: string; label: string; current: boolean };
const OPTION = /^[\s│|]*(❯|›|>)?\s*(\d{1,2})[.)]\s+(.+?)[\s│|]*$/;
function scanChoices(t: XTerm): Choice[] {
  const b = t.buffer.active;
  const found: Choice[] = [];
  for (let y = b.baseY; y < b.baseY + t.rows; y++) {
    const line = b.getLine(y)?.translateToString(true) ?? "";
    const m = OPTION.exec(line);
    if (!m) {
      // a prompt further down: what was above is the chat's text, not an open menu
      if (/^[\s│|]*[❯›>](\s|$)/.test(line)) found.length = 0;
      continue;
    }
    // A "1." starts a new list: keep only the last one on screen.
    if (m[2] === "1") found.length = 0;
    if (Number(m[2]) === found.length + 1) found.push({ n: m[2], label: m[3], current: !!m[1] });
  }
  // Only a menu with the selection marker, not a numbered list in the agent's answer.
  return found.length >= 2 && found.some((c) => c.current) ? found : [];
}

export function Terminal({ id }: { id: string }) {
  const term = useApp((s) => s.terms.find((t) => t.id === id));
  const agent = useApp((s) => s.agents[id]);
  const readonly = useApp((s) => s.machines.find((m) => m.id === s.current)?.access === "readonly");
  const online = useApp((s) => s.conn[s.current ?? ""]?.state === "online");
  const ownName = useRef<string | undefined>(undefined);
  ownName.current = useApp((s) => s.info?.deviceName);
  const box = useRef<HTMLDivElement>(null);
  const xt = useRef<XTerm | null>(null);
  const [info, setInfo] = useState<PtyInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [exited, setExited] = useState(false);
  const [text, setText] = useKept(`term:${id}`, "");
  /** The message box has the focus: the choices fold away to leave the terminal room. */
  const [typing, setTyping] = useState(false);
  /** Attach again (after a reconnect). */
  const reattach = useRef<() => void>(() => {});
  const [menu, setMenu] = useState(false);
  const [stop, setStop] = useState(false);
  const [fontSize, setFontSize] = useState(() => Number(localStorage.getItem("devcat.mobile.termFont")) || 11);
  /** A terminal this phone started wraps its lines at the phone's width. Any other one keeps the
   *  size the computer gives it (the computer that shows it keeps its size): with "fit" on (the
   *  default) its text gets smaller so its lines fit the phone's width, else they're read by
   *  scrolling sideways. */
  const [fitWidth, setFitWidthState] = useState(() => localStorage.getItem("devcat.mobile.termFit") !== "0");
  const setFitWidth = (on: boolean) => { setFitWidthState(on); localStorage.setItem("devcat.mobile.termFit", on ? "1" : "0"); };
  const fitRef = useRef(fitWidth);
  fitRef.current = fitWidth;
  const fontRef = useRef(fontSize);
  fontRef.current = fontSize;
  const readonlyRef = useRef(readonly);
  readonlyRef.current = readonly;
  /** This phone sizes the terminal: one it started ("phone:"). A guess until the computer answers:
   *  one that says `resized: false` sizes it itself (DevCat since 0.38 lets a phone size only what it
   *  started; before, a terminal another computer started said "phone:" too). */
  const sizesIt = useRef(false);
  /** The text size at which the terminal's lines fit the phone's width (not below `MIN_FONT`). */
  const fitView = (t: XTerm) => {
    const el = box.current?.parentElement;
    if (!el) return;
    let size = fontRef.current;
    if (!sizesIt.current && fitRef.current && el.clientWidth > 0 && t.cols > 0) {
      const fits = Math.floor(((el.clientWidth - 10) / (t.cols * CELL)) * 2) / 2;
      size = Math.max(MIN_FONT, Math.min(size, fits));
    }
    if (t.options.fontSize !== size) t.options.fontSize = size;
  };
  /** Ask the computer for this size; the view follows only if it did, so lines are never cut off
   *  by a view narrower than the program writes. */
  const resizeTo = async (t: XTerm, want: { cols: number; rows: number }): Promise<boolean> => {
    const r = await host<{ resized?: boolean } | null>("pty_resize", { id, cols: want.cols, rows: want.rows }).then((v) => v, () => undefined);
    if (r === undefined) return false;
    // `resized: false`: not this phone's to size; null: a computer before PR #170 (it resized it)
    if (r && r.resized === false) {
      sizesIt.current = false;
      if (xt.current === t) fitView(t);
      return false;
    }
    if (xt.current === t) t.resize(want.cols, want.rows);
    return true;
  };
  const [choices, setChoices] = useState<Choice[]>([]);
  /** Typing straight into the terminal; off, tapping it only scrolls (no keyboard popping up). */
  const [keyboard, setKeyboard] = useState(false);
  /** The terminal is scrolled up from its newest line. */
  const [scrolledUp, setScrolledUp] = useState(false);

  const write = (data: string) => {
    if (readonly) return;
    void host("pty_write", { id, data }).catch(toastErr);
  };

  // attach: scrollback first, then live output
  useEffect(() => {
    let disposed = false;
    const t = new XTerm({ fontFamily: FONT, fontSize, lineHeight: 1.1, cursorBlink: false, scrollback: 5000, allowProposedApi: true, theme: termTheme(useTheme.getState().light), convertEol: false });
    loadUnicode(t);
    xt.current = t;
    // light / dark follows the phone's look at once
    const unTheme = useTheme.subscribe((s, prev) => { if (s.light !== prev.light) t.options.theme = termTheme(s.light); });
    t.onData((d) => write(d));
    t.onScroll(() => { const b = t.buffer.active; setScrolledUp(b.viewportY < b.baseY); });
    let first = true;
    const attach = async () => {
      try {
        // `redraw`: the whole output so far is shown below, written at other sizes over time; the
        // program draws its screen again after it (older computers ignore it)
        const r = await host<{ info: PtyInfo; data: string }>("pty_attach", { id, redraw: true });
        if (disposed) return;
        if (first) {
          first = false;
          sizesIt.current = !readonlyRef.current && fromPhone(r.info, ownName.current);
          setInfo(r.info);
        }
        // the screen at the size it was written in; then a terminal started here gets the phone's
        // size (the program draws again at it); any other keeps its size and only the text fits
        t.resize(r.info.cols, r.info.rows);
        if (!t.element && box.current) t.open(box.current);
        t.reset();
        t.write(b64ToBytes(r.data), rescan);
        t.scrollToBottom();
        setError(null);
        setKeys(t, keyboardRef.current);
        fitView(t);
        const size = box.current ? phoneSize(box.current, fontRef.current) : null;
        if (size && sizesIt.current && (size.cols !== t.cols || size.rows !== t.rows)) void resizeTo(t, size);
      } catch (e) {
        if (!disposed) setError(typeof e === "string" ? e : String(e));
      }
    };
    let scan: ReturnType<typeof setTimeout> | null = null;
    const rescan = () => {
      if (scan) clearTimeout(scan);
      scan = setTimeout(() => { if (!disposed) setChoices(scanChoices(t)); }, 150);
    };
    const offOut = onEvent<{ id: string; data: string }>("pty-output", (p) => { if (p.id === id) t.write(b64ToBytes(p.data), rescan); });
    const offLag = onEvent<{ id: string }>("pty-lagged", (p) => { if (p.id === id) void attach(); });
    // the computer (or the computer that shows it) gave it another size: draw at that size
    const offSize = onEvent<{ id: string; cols: number; rows: number }>("pty-resize", (p) => {
      if (p.id !== id || xt.current !== t || typeof p.cols !== "number" || typeof p.rows !== "number") return;
      if (p.cols !== t.cols || p.rows !== t.rows) t.resize(Math.max(p.cols, 2), Math.max(p.rows, 2));
      fitView(t);
    });
    const offExit = onEvent<{ id: string }>("pty-exit", (p) => { if (p.id === id) setExited(true); });
    void attach();
    reattach.current = () => void attach();
    const onVis = () => { if (!document.hidden) void attach(); };
    document.addEventListener("visibilitychange", onVis);
    // Touch scrolling: xterm scrolls its history with a wheel only, so a finger dragged up or down
    // over the terminal scrolls it here (sideways stays with the page, for "normal text size").
    let touch: { x: number; y: number; acc: number; vertical: boolean | null } | null = null;
    const lineHeight = () => (Number(t.options.fontSize) || 11) * 1.1 * 1.17;
    const onTouchStart = (e: TouchEvent) => {
      if (e.touches.length !== 1) { touch = null; return; }
      touch = { x: e.touches[0].clientX, y: e.touches[0].clientY, acc: 0, vertical: null };
    };
    const onTouchMove = (e: TouchEvent) => {
      if (!touch || e.touches.length !== 1) return;
      const { clientX: x, clientY: y } = e.touches[0];
      if (touch.vertical === null) {
        const dx = Math.abs(x - touch.x), dy = Math.abs(y - touch.y);
        if (dx < 6 && dy < 6) return;
        touch.vertical = dy >= dx;
      }
      if (!touch.vertical) return;
      e.preventDefault();
      touch.acc += touch.y - y;
      touch.y = y;
      const lines = Math.trunc(touch.acc / lineHeight());
      if (lines) {
        if (t.buffer.active.type === "alternate") {
          // a full-screen program (Claude Code, less, vim) has no scrollback here: send it the
          // wheel, which xterm turns into what the program asked for (mouse wheel or arrows)
          t.element?.querySelector(".xterm-screen")?.dispatchEvent(new WheelEvent("wheel", { deltaY: lines * lineHeight(), deltaMode: 0, bubbles: true, cancelable: true, clientX: x, clientY: y }));
        } else {
          t.scrollLines(lines);
        }
        touch.acc -= lines * lineHeight();
      }
    };
    const onTouchEnd = () => { touch = null; };
    const area = box.current;
    area?.addEventListener("touchstart", onTouchStart, { passive: true });
    area?.addEventListener("touchmove", onTouchMove, { passive: false });
    area?.addEventListener("touchend", onTouchEnd);
    return () => {
      disposed = true;
      unTheme();
      if (scan) clearTimeout(scan);
      offOut(); offLag(); offExit(); offSize();
      document.removeEventListener("visibilitychange", onVis);
      area?.removeEventListener("touchstart", onTouchStart);
      area?.removeEventListener("touchmove", onTouchMove);
      area?.removeEventListener("touchend", onTouchEnd);
      void host("pty_detach", { id }).catch(() => {});
      t.dispose();
      xt.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  // the computer forgot this phone followed the terminal while it was away: attach again
  const wasOffline = useRef(!online);
  useEffect(() => {
    if (!online) wasOffline.current = true;
    else if (wasOffline.current) {
      wasOffline.current = false;
      reattach.current();
    }
  }, [online]);

  // keyboard on/off: xterm types through a hidden textarea; read-only, focusing it shows no keyboard
  const keyboardRef = useRef(keyboard);
  useEffect(() => {
    keyboardRef.current = keyboard;
    if (xt.current) setKeys(xt.current, keyboard);
  }, [keyboard]);

  /** Send keys from a button, and put the keyboard away unless it's wanted. */
  const press = (seq: string) => {
    write(seq);
    if (!keyboard) (document.activeElement as HTMLElement | null)?.blur();
  };

  // text size, and the phone's width: again when the text size changes and when the phone turns
  // (or the keyboard opens). Only a terminal started here is resized; any other keeps its size.
  useEffect(() => {
    const t = xt.current;
    const el = box.current;
    if (!t || !info || !el) return;
    const apply = () => {
      if (!sizesIt.current) return fitView(t);
      t.options.fontSize = fontSize;
      if (el.clientWidth === 0) return;
      const want = phoneSize(el, fontSize);
      if (want.cols !== t.cols || want.rows !== t.rows) void resizeTo(t, want);
    };
    apply();
    localStorage.setItem("devcat.mobile.termFont", String(fontSize));
    window.addEventListener("resize", apply);
    applyRef.current = apply;
    return () => window.removeEventListener("resize", apply);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fontSize, fitWidth, info]);

  // The terminal's room changed (the keyboard, the choices): a terminal of this phone's takes the
  // new size, and the newest line stays in view, unless scrolled up to read.
  const applyRef = useRef(() => {});
  const toNewest = () => {
    const t = xt.current;
    const view = box.current?.parentElement;
    if (!t?.element || !view || t.buffer.active.viewportY < t.buffer.active.baseY) return;
    // the last line with something on it, or the cursor's: a fresh shell's screen is mostly empty
    const b = t.buffer.active;
    let last = b.cursorY;
    for (let y = t.rows - 1; y > last; y--) if (b.getLine(b.baseY + y)?.translateToString(true).trim()) { last = y; break; }
    const screen = t.element.querySelector<HTMLElement>(".xterm-screen");
    if (screen) view.scrollTop = Math.max(0, ((last + 1) * screen.clientHeight) / t.rows + 8 - view.clientHeight);
  };
  const resized = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useResize(box, () => {
    toNewest();
    // once the keyboard is done moving: one new size for the program, not one per frame
    clearTimeout(resized.current);
    resized.current = setTimeout(() => { applyRef.current(); requestAnimationFrame(toNewest); }, 200);
  });
  useEffect(() => () => clearTimeout(resized.current), []);

  const send = () => {
    if (!online) return; // what's typed stays for when it's back
    // an empty Send presses Enter, which would approve what a permission menu has selected
    if (!text) {
      if (choices.length || (xt.current && scanChoices(xt.current).length)) toast("Pick a choice, or press ⏎ in the key row.");
      else write("\r");
      return;
    }
    // Enter after the text would answer a menu with what it has selected, unless that choice takes text
    const menu = xt.current ? scanChoices(xt.current) : choices;
    const picked = menu.find((c) => c.current);
    if (picked && !/\b(tell|type)\b/i.test(picked.label)) {
      toast("A menu is open. Pick a choice first, then send your text.");
      return;
    }
    write(text);
    // A separate Enter, so the program doesn't treat it as part of a paste.
    setTimeout(() => write("\r"), 60);
    setText("");
  };

  // images: sent to the computer, then their path pasted in (Claude Code shows it as [Image #n])
  const picker = useRef<HTMLInputElement>(null);
  const [sending, setSending] = useState(0);
  const attach = async (files: Blob[]) => {
    let added = 0;
    for (const f of files) {
      setSending((n) => n + 1);
      try {
        const path = await uploadPasteImage(f);
        // As a paste (bracketed), like dropping the file on the terminal; a shell just gets the path.
        write(term?.agent ? `\x1b[200~${path}\x1b[201~` : `${path.includes(" ") ? `"${path}"` : path} `);
        added++;
      } catch (e) {
        toastErr(e);
      } finally {
        setSending((n) => n - 1);
      }
    }
    if (added) toast(added > 1 ? `${added} images added` : "Image added", "ok");
  };
  const pastedImages = (e: ClipboardEvent) => {
    const imgs = Array.from(e.clipboardData.files).filter((f) => f.type.startsWith("image/"));
    if (!imgs.length) return;
    e.preventDefault();
    void attach(imgs);
  };

  /** A page up / down: through the scrollback, or for a full-screen program (no scrollback
   *  here) as Page Up / Page Down keys. Down while scrolled up goes back to the newest line. */
  const scrollPage = (dir: -1 | 1) => {
    const t = xt.current;
    if (!t) return;
    if (t.buffer.active.type === "alternate") { if (!readonly) write(dir < 0 ? "\x1b[5~" : "\x1b[6~"); return; }
    if (dir > 0 && scrolledUp) t.scrollToBottom(); else t.scrollPages(dir);
  };

  const st = agent?.status;
  const sub = exited ? "exited" : st === "waiting" ? <span className="text-warn">⚠ {agent?.message ?? "waiting for you"}</span> : st === "working" ? <span className="text-warn">◐ working</span> : st === "idle" ? <span className="text-ok">✓ done</span> : (term?.program ?? info?.program ?? "");

  return (
    <Screen title={folderName(cwdOf(term ?? info ?? undefined, agent)) || "Terminal"} sub={sub} scroll={false} className="flex flex-col gap-2 p-2"
      right={<button aria-label="Terminal menu" className="flex size-9 items-center justify-center text-muted" onClick={() => setMenu(true)}><MoreVertical className="size-5" /></button>}>
      <OfflineNote />
      {error && <ErrorBox error={error} />}
      {/* one layout for every terminal and agent: the live terminal, keys, and the message box
          (a Claude Code session's history is in the menu: "Open session transcript") */}
      <div className="relative min-h-0 flex-1">
        <div className="h-full overflow-auto rounded-xl border border-line bg-term p-1" onPasteCapture={readonly ? undefined : pastedImages}>
          <div ref={box} className="h-full min-w-full" />
        </div>
        {/* scrolling without a wheel: a page up, and back to the newest */}
        <div className="absolute right-2 bottom-2 flex flex-col items-end gap-1.5">
          <button aria-label="Scroll up a page" onClick={() => scrollPage(-1)} className="flex size-9 items-center justify-center rounded-full border border-line bg-raised/95 shadow-lg active:bg-hover"><ChevronUp className="size-5" /></button>
          <button aria-label={scrolledUp ? "Back to the newest" : "Scroll down a page"} onClick={() => scrollPage(1)}
            className={clsx("flex size-9 items-center justify-center rounded-full border shadow-lg active:bg-hover", scrolledUp ? "border-accent bg-accent text-accent-fg" : "border-line bg-raised/95")}>
            {scrolledUp ? <ChevronsDown className="size-5" /> : <ChevronDown className="size-5" />}
          </button>
        </div>
      </div>
      {!readonly && choices.length > 0 && (typing || keyboard ? (
        <button onClick={() => { (document.activeElement as HTMLElement | null)?.blur(); if (xt.current) setKeys(xt.current, false); setKeyboard(false); setTyping(false); }}
          className="flex shrink-0 items-center justify-center gap-1.5 rounded-lg border border-accent/50 bg-accent/10 py-1.5 text-[12.5px] font-semibold text-accent">
          <ChevronUp className="size-4" />{choices.length} choices: tap to show
        </button>
      ) : (
        <div className="space-y-1.5">
          {choices.map((c) => (
            <button key={c.n} onClick={() => press(c.n)} className={clsx("flex w-full items-center gap-2.5 rounded-xl border px-3 py-2.5 text-left active:bg-line", c.current ? "border-accent bg-accent/10" : "border-line bg-raised")}>
              <span className="flex size-6 shrink-0 items-center justify-center rounded-full bg-hover font-mono text-[12px] font-bold">{c.n}</span>
              <span className="min-w-0 flex-1 text-[13.5px] leading-snug">{c.label}</span>
            </button>
          ))}
        </div>
      ))}
      {exited && <div className="rounded-lg bg-hover px-3 py-1.5 text-center text-[12px] text-muted">The program exited.</div>}
      {readonly ? (
        <div className="rounded-lg bg-hover px-3 py-2 text-center text-[12px] text-muted">Read-only access: you can watch but not type.</div>
      ) : (
        <>
          <div className="flex gap-1.5 overflow-x-auto pb-0.5">
            <button aria-label={keyboard ? "Hide keyboard" : "Type in the terminal"} aria-pressed={keyboard} onClick={() => { if (xt.current) setKeys(xt.current, !keyboard); setKeyboard(!keyboard); }}
              className={clsx("flex h-11 min-w-11 shrink-0 items-center justify-center rounded-lg border px-2", keyboard ? "border-accent bg-accent/15 text-accent" : "border-line bg-hover")}>
              <Keyboard className="size-4" />
            </button>
            {KEYS.map(([label, seq]) => (
              <button key={label} onClick={() => press(seq)} className="h-11 min-w-11 shrink-0 rounded-lg border border-line bg-hover px-2 font-mono text-[14px] font-semibold active:bg-line">{label}</button>
            ))}
          </div>
          <div className="flex items-end gap-2">
            <input ref={picker} type="file" accept="image/*" multiple hidden onChange={(e) => { const fs = Array.from(e.target.files ?? []); e.target.value = ""; void attach(fs); }} />
            <button aria-label="Add image" disabled={sending > 0} onClick={() => picker.current?.click()} className="flex size-11 shrink-0 items-center justify-center rounded-full border border-line bg-hover text-muted active:bg-line disabled:opacity-60">
              {sending > 0 ? <Spinner /> : <ImagePlus className="size-5" />}
            </button>
            <TextArea onPaste={pastedImages} rows={1} className="max-h-28 min-h-11 flex-1 resize-none" placeholder={term?.agent ? "Message Claude…" : "Type a command…"} value={text}
              onFocus={() => setTyping(true)} onBlur={() => setTyping(false)}
              onChange={(e) => setText(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); send(); } }} />
            <button aria-label="Send" onClick={send} disabled={!online} className="flex size-11 shrink-0 items-center justify-center rounded-full bg-accent text-accent-fg active:brightness-90 disabled:opacity-40"><Send className="size-5" /></button>
          </div>
        </>
      )}
      <Sheet open={menu} onClose={() => setMenu(false)} title={folderName(cwdOf(term ?? info ?? undefined, agent))}>
        <div className="text-[12px] text-muted">{cwdOf(term ?? info ?? undefined, agent)} · {info?.program} · {info && (startedFrom(info) ? `started from ${startedFrom(info)}` : "started on the computer")}{info ? ` ${ago(info.startedAt)}` : ""}</div>
        {/* a terminal started elsewhere keeps the computer's size: its text fits the width, or scrolls */}
        {!sizesIt.current && <Item onClick={() => { setFitWidth(!fitWidth); setMenu(false); }} title={fitWidth ? "Normal text size" : "Fit lines to the phone's width"}
          meta={fitWidth ? "Scroll sideways to read long lines" : "Smaller text, no sideways scrolling"} />}
        <div className="flex items-center gap-2 rounded-xl bg-raised px-3 py-2">
          <span className="flex-1 font-semibold">Text size</span>
          <Btn size="sm" onClick={() => setFontSize((s) => Math.max(7, s - 1))}>A−</Btn>
          <span className="w-6 text-center tabular-nums">{fontSize}</span>
          <Btn size="sm" onClick={() => setFontSize((s) => Math.min(18, s + 1))}>A+</Btn>
        </div>
        <Item onClick={() => { setMenu(false); const dir = cwdOf(term ?? info ?? undefined, agent); nav.push({ s: "files", dir, root: dir }); }} icon={<FolderOpen className="size-4" />} title="Browse files" chevron />
        {agent?.sessionId && agent.cwd && (
          <Item onClick={() => { setMenu(false); nav.push({ s: "transcript", cwd: agent.cwd!, sessionId: agent.sessionId!, title: folderName(agent.cwd) }); }} icon={<History className="size-4" />} title="History" meta="The whole session, as a chat you can scroll" chevron />
        )}
        {!readonly && <Item onClick={() => { setMenu(false); setStop(true); }} icon={<Square className="size-4 text-danger" />} title={<span className="text-danger">{term?.agent ? "Stop agent" : "Close terminal"}</span>} />}
      </Sheet>
      <Confirm open={stop} danger title={term?.agent ? "Stop this agent?" : "Close this terminal?"} confirm="Stop"
        onCancel={() => setStop(false)}
        onConfirm={() => { setStop(false); void host("pty_close", { id }).then(() => nav.back()).catch(toastErr); }}>
        {info && !startedFrom(info) ? <>It was started on the computer; it closes there too.</> : <>The program is ended on the computer.</>}
      </Confirm>
    </Screen>
  );
}

// ------------------------------------------------------------------ new chat

export function NewChat({ cwd: initial }: { cwd?: string }) {
  const projects = useLoad(() => host<ClaudeProject[]>("claude_projects"), []);
  const providers = useLoad(() => host<AiProvider[]>("ai_providers_list"), []);
  const [cwd, setCwd] = useState(initial ?? "");
  const [other, setOther] = useState("");
  const [provider, setProvider] = useState("");
  const [msg, setMsg] = useState("");
  const [busy, setBusy] = useState(false);
  const recent = useMemo(() => [...(projects.data ?? [])].sort((a, b) => (b.lastActive ?? "").localeCompare(a.lastActive ?? "")).slice(0, 8), [projects.data]);
  useEffect(() => { if (!cwd && recent[0]) setCwd(recent[0].cwd); }, [recent, cwd]);
  const folder = other.trim() || cwd;

  const kind = (providers.data ?? []).find((p) => p.id === provider)?.kind;
  const agent = kind === "agent";

  const start = async () => {
    if (agent) {
      // DevCat Agent: a chat, not a terminal
      nav.replace({ s: "agentchat", cwd: folder, providerId: provider, sessionId: null, first: msg.trim() || undefined });
      return;
    }
    if ((!provider || kind === "claude") && !claudeAsTerminal()) {
      // Claude Code (its own login, for a connection): a chat too, unless the phone prefers the
      // terminal (the agent picker's setting); "Open as terminal" is in its menu
      nav.replace({ s: "claudechat", cwd: folder, providerId: provider, sessionId: null, first: msg.trim() || undefined });
      return;
    }
    setBusy(true);
    try {
      const { cols, rows } = termSize();
      const args = msg.trim() ? [msg.trim()] : [];
      const info = await host<PtyInfo>("pty_open", { cwd: folder, program: provider ? null : "claude", args, cols, rows, providerId: provider || null });
      useApp.setState({ terms: [...useApp.getState().terms.filter((t) => t.id !== info.id), info] });
      nav.replace({ s: "terminal", id: info.id });
    } catch (e) {
      toastErr(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Screen title="New chat">
      <Section>Project folder (on the computer)</Section>
      {projects.loading ? <Loading /> : projects.error ? <ErrorBox error={projects.error} /> : recent.map((p) => (
        <button key={p.cwd} onClick={() => { setCwd(p.cwd); setOther(""); }} className={clsx("flex w-full items-center gap-3 rounded-xl bg-raised px-3 py-2.5 text-left", cwd === p.cwd && !other && "ring-1 ring-accent")}>
          <span className={clsx("size-4 shrink-0 rounded-full border-2", cwd === p.cwd && !other ? "border-accent bg-[radial-gradient(var(--color-accent)_40%,transparent_45%)]" : "border-faint")} />
          <span className="min-w-0 flex-1"><span className="block truncate font-semibold">{folderName(p.cwd)}</span><span className="block truncate text-[11px] text-muted">{p.cwd} · {p.sessionCount} sessions</span></span>
        </button>
      ))}
      <Field label="Or another folder" hint="A full path on the computer, e.g. ~/Projects/api">
        <Input value={other} placeholder="~/Projects/…" onChange={(e) => setOther(e.target.value)} />
      </Field>
      <Field label="Agent">
        <select className="h-11 w-full rounded-xl border border-line bg-panel px-3 text-[14px]" value={provider} onChange={(e) => setProvider(e.target.value)}>
          <option value="">Claude Code</option>
          {(providers.data ?? []).filter((p) => p.id !== "claude").map((p) => <option key={p.id} value={p.id}>{p.login ? `${p.name} · ${p.login}` : p.name}</option>)}
        </select>
      </Field>
      <Field label="First message (optional)">
        <TextArea rows={3} value={msg} placeholder="Fix the failing checkout tests" onChange={(e) => setMsg(e.target.value)} />
      </Field>
      <button className="text-[13px] font-semibold text-accent" onClick={() => nav.push({ s: "sessions", cwd: folder || undefined })}>↺ Resume a previous session instead</button>
      <Btn variant="primary" block loading={busy} disabled={!folder} onClick={() => void start()}>Start</Btn>
    </Screen>
  );
}

// ------------------------------------------------------------------ sessions

export function Sessions({ cwd: initial }: { cwd?: string }) {
  const projects = useLoad(() => host<ClaudeProject[]>("claude_projects"), []);
  const readonly = useApp((s) => s.machines.find((m) => m.id === s.current)?.access === "readonly");
  // folders the other agents have sessions in: full access only (an older computer has no list)
  const theirs = useLoad(() => (readonly ? Promise.resolve([] as AiFolder[]) : host<AiFolder[]>("ai_folders").catch(() => [] as AiFolder[])), [readonly]);
  const own = useFocus((f) => f.projects);
  const desktop = useFocus((f) => f.desktop);
  const focus = useFocus((f) => f.focus);
  const shown = useInFocus();
  // Claude Code's and the other agents' folders by their last session, then the folders of the
  // computer's projects without one; the focused project's only (all, if none of them is listed)
  const sorted = useMemo(() => {
    const all = historyFolders([...(projects.data ?? []), ...(theirs.data ?? [])], [...own.flatMap((p) => p.folders ?? []), ...Object.keys(desktop)]);
    const mine = all.filter((p) => shown(p.cwd));
    return mine.length ? mine : all;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projects.data, theirs.data, own, desktop, focus]);
  const [kept, keep] = useKept("history:cwd", "");
  const [picked, setPicked] = useState(initial || kept);
  const cwd = picked || (projects.loading ? "" : sorted[0]?.cwd ?? "");
  // a picked folder stays on this screen's place in the stack (coming back keeps it) and for next time
  const route = useRef(top());
  const setCwd = (c: string) => {
    if (route.current.s === "sessions") route.current.cwd = c;
    setPicked(c);
    keep(c);
  };
  const sessions = useLoad(() => (cwd ? host<SessionMeta[]>("claude_sessions", { cwd }) : Promise.resolve([] as SessionMeta[])), [cwd]);
  const providers = useLoad(() => host<AiProvider[]>("ai_providers_list"), []);
  const agentProvider = (providers.data ?? []).find((p) => p.kind === "agent");
  // DevCat Agent chats (a computer without agent_sessions has none)
  const chats = useLoad(() => (cwd && agentProvider ? host<AgentSession[]>("agent_sessions", { cwd }).catch(() => []) : Promise.resolve([] as AgentSession[])), [cwd, agentProvider?.id]);
  // the other coding agents' (Codex, Antigravity…): only for a device with full access
  const [kind, setKind] = useKept<"claude" | "agent" | "other">("history:kind", "claude");
  const others = useLoad(() => (cwd && kind === "other" ? host<AiSessions>("ai_sessions", { cwd }).catch((e) => { throw tooOld(e); }) : Promise.resolve(null)), [cwd, kind === "other"]);
  const [q, setQ] = useKept("history:q", "");
  const list = (sessions.data ?? []).filter((s) => !q || s.title.toLowerCase().includes(q.toLowerCase()));
  const chatList = (chats.data ?? []).filter((s) => !q || s.title.toLowerCase().includes(q.toLowerCase()));
  const otherList = (others.data?.sessions ?? []).filter((s) => s.kind !== "claude" && s.kind !== "agent" && (!q || s.title.toLowerCase().includes(q.toLowerCase())));
  const kinds: { value: typeof kind; label: string }[] = [
    { value: "claude", label: "Claude Code" },
    ...(agentProvider ? [{ value: "agent" as const, label: "DevCat Agent" }] : []),
    ...(readonly ? [] : [{ value: "other" as const, label: "Other agents" }]),
  ];
  return (
    <Screen title="Session history" sub={cwd || undefined}>
      {projects.error && <ErrorBox error={projects.error} />}
      <div className="-mx-3 flex gap-1.5 overflow-x-auto px-3 pb-1">
        {[...(cwd && !sorted.slice(0, 30).some((p) => p.cwd === cwd) ? [{ cwd }] : []), ...sorted.slice(0, 30)].map((p) => (
          <button key={p.cwd} onClick={() => setCwd(p.cwd)} className={clsx("shrink-0 rounded-full px-3 py-1.5 text-[12.5px]", p.cwd === cwd ? "bg-accent/20 font-semibold text-accent" : "bg-hover text-muted")}>{folderName(p.cwd)}</button>
        ))}
      </div>
      {kinds.length > 1 && <Seg value={kind} onChange={setKind} options={kinds} />}
      <Input placeholder="Search sessions" value={q} onChange={(e) => setQ(e.target.value)} />
      {kind === "other" && others.data?.notes.filter((n) => n.failed).map((n) => <p key={n.kind + n.why} className="text-[12px] text-muted">{n.why}</p>)}
      {kind === "other" ? (
        others.loading ? <Loading /> : others.error ? <ErrorBox error={others.error} /> : otherList.length === 0 ? <Empty title="No sessions of other agents here yet" /> : otherList.map((s) => (
          <Item key={`${s.kind}/${s.id}`} onClick={() => nav.push({ s: "conversation", cwd, session: s })} title={s.title}
            meta={`${KIND_LABEL[s.kind]} · ${s.messageCount} messages${s.gitBranch ? ` · ${s.gitBranch}` : ""}`} right={<span className="text-[11px] text-muted">{ago(s.updatedAt)}</span>} />
        ))
      ) : kind === "agent" && agentProvider ? (
        chats.loading ? <Loading /> : chatList.length === 0 ? <Empty title="No DevCat Agent chats here yet" /> : chatList.map((s) => (
          <Item key={s.id} onClick={() => nav.push({ s: "agentchat", cwd, providerId: agentProvider.id, sessionId: s.id })} icon={<Bot className="size-4" />} title={s.title}
            meta={`${s.messages} message${s.messages === 1 ? "" : "s"}`} right={<span className="text-[11px] text-muted">{ago(s.updatedMs)}</span>} />
        ))
      ) : sessions.loading ? <Loading /> : sessions.error ? <ErrorBox error={sessions.error} /> : list.length === 0 ? <Empty title="No sessions here yet" /> : list.map((s) => (
        <Item key={s.id} onClick={() => nav.push({ s: "transcript", cwd, sessionId: s.id, title: s.title })} title={s.title}
          meta={`${s.messageCount} messages${s.gitBranch ? ` · ${s.gitBranch}` : ""}${s.costUsd ? ` · $${s.costUsd.toFixed(2)}` : ""}`}
          right={<span className="text-[11px] text-muted">{ago(s.updatedAt)}</span>} />
      ))}
    </Screen>
  );
}

type AiFolder = { cwd: string; lastActive?: string | null };

/** One list of folders: `seen` (with sessions, several agents may name the same one) newest first,
 *  then `others`. Folders on SSH hosts stay on the computer. */
function historyFolders(seen: AiFolder[], others: string[]): AiFolder[] {
  const by = new Map<string, string>();
  for (const f of [...seen, ...others.map((cwd) => ({ cwd, lastActive: null }))]) {
    const cwd = f.cwd.replace(/(?<=.)[\\/]+$/, "");
    if (!cwd || /^[a-z]+:\/\//i.test(cwd)) continue;
    const at = f.lastActive ? new Date(f.lastActive).toISOString() : "";
    if (!by.has(cwd) || at > by.get(cwd)!) by.set(cwd, at);
  }
  return [...by].map(([cwd, lastActive]) => ({ cwd, lastActive })).sort((a, b) => b.lastActive.localeCompare(a.lastActive));
}

/** What a computer without `ai_sessions` / `ai_conversation` says, in words that help. */
const tooOld = (e: unknown) => (String(e).includes("available from a paired device") ? "DevCat on the computer is too old for this. Update it there." : e);

/** A past session of any coding agent as text: to read, copy, and go on with in a terminal. */
export function Conversation({ cwd, session: s }: { cwd: string; session: AiSession }) {
  const label = KIND_LABEL[s.kind];
  const c = useLoad(() => host<AiConversation>("ai_conversation", { cwd, kind: s.kind, sessionId: s.id, providerId: s.providerId ?? null }).catch((e) => { throw tooOld(e); }), [cwd, s.kind, s.id]);
  const providers = useLoad(() => host<AiProvider[]>("ai_providers_list"), []);
  const provider = s.resume.length ? connectionFor(s, providers.data ?? []) : null;
  const [busy, setBusy] = useState(false);
  const resume = async (p: AiProvider) => {
    setBusy(true);
    try {
      const { cols, rows } = termSize();
      const info = await host<PtyInfo>("pty_open", { cwd, program: null, args: s.resume, cols, rows, providerId: p.id });
      useApp.setState({ terms: [...useApp.getState().terms, info] });
      nav.push({ s: "terminal", id: info.id });
    } catch (e) {
      toastErr(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Screen title={s.title} sub={`${label} · ${folderName(cwd)}`} right={provider ? <Btn size="sm" variant="primary" loading={busy} onClick={() => void resume(provider)}>Resume</Btn> : undefined}>
      {!s.resume.length ? <p className="text-[12px] text-muted">{label} can't go on with one past session. You can read and copy it here.</p>
        : providers.data && !provider && <p className="text-[12px] text-muted">The computer has no {label} connection to go on with this session.</p>}
      {c.loading ? <Loading /> : c.error ? <ErrorBox error={c.error} /> : c.data && (
        <>
          <Btn block onClick={() => void copyText(c.data!.markdown).then(() => toast("Conversation copied", "ok"), toastErr)}><Copy className="size-4" />Copy conversation</Btn>
          {c.data.hidden && <p className="text-[11px] text-muted">Values that look like secrets are replaced by [hidden].</p>}
          <Markdown text={c.data.markdown} className="selectable text-[13px]" />
        </>
      )}
      <div className="h-2" />
    </Screen>
  );
}

type AgentSession = { id: string; title: string; updatedMs: number; messages: number };

type Block = { kind: "me" | "ai" | "tool"; text: string };

function blocks(entries: any[]): Block[] {
  const out: Block[] = [];
  for (const e of entries) {
    const role = e?.message?.role ?? e?.type;
    const content = e?.message?.content;
    if (role !== "user" && role !== "assistant") continue;
    if (typeof content === "string") {
      if (content.trim() && !content.startsWith("<")) out.push({ kind: role === "user" ? "me" : "ai", text: content });
      continue;
    }
    for (const c of Array.isArray(content) ? content : []) {
      if (c?.type === "text" && c.text?.trim()) {
        if (role === "user" && c.text.startsWith("<")) continue; // command / system wrappers
        out.push({ kind: role === "user" ? "me" : "ai", text: c.text });
      } else if (c?.type === "tool_use") {
        const input = c.input ?? {};
        const arg = input.command ?? input.file_path ?? input.path ?? input.pattern ?? input.url ?? input.description ?? "";
        out.push({ kind: "tool", text: `${c.name}${arg ? ` ${String(arg).split("\n")[0].slice(0, 120)}` : ""}` });
      }
    }
  }
  return out;
}

export function Transcript({ cwd, sessionId, title }: { cwd: string; sessionId: string; title: string }) {
  const t = useLoad(() => host<unknown[]>("claude_transcript", { cwd, sessionId }), [cwd, sessionId]);
  const list = useMemo(() => blocks(t.data ?? []), [t.data]);
  const [mode, setMode] = useState<"all" | "chat">("all");
  const [busy, setBusy] = useState(false);
  // Claude Code connections (the built-in login and the ones with another account): which one resumes it
  // Loaded here (no plan usage needed); Resume waits for it, so a quick tap or a failed load never
  // falls back to the default account without asking.
  const prov = useLoad(() => host<AiProvider[]>("ai_providers_list"), []);
  const accounts = useMemo<AgentChoice[]>(() => {
    const l = prov.data ?? [];
    const builtin = l.find((p) => p.id === "claude");
    return [
      { id: "", name: "Claude Code", chat: false, kind: "claude", login: builtin?.login },
      ...l.filter((p) => p.kind === "claude" && p.id !== "claude").map((p) => ({ id: p.id, name: p.name, chat: false, kind: p.kind, login: p.login })),
    ];
  }, [prov.data]);
  const [pickAccount, setPickAccount] = useState(false);
  const readonly = useApp((s) => s.machines.find((m) => m.id === s.current)?.access === "readonly");
  /** The whole conversation as Markdown (secrets hidden there); a read-only device may not. */
  const copy = () => host<AiConversation>("ai_conversation", { cwd, kind: "claude", sessionId, providerId: null })
    .then((c) => copyText(c.markdown)).then(() => toast("Conversation copied", "ok"), (e) => toastErr(tooOld(e)));
  /** Resume as a chat with the account picked. */
  const go = (a: AgentChoice) => nav.replace({ s: "claudechat", cwd, providerId: a.id, sessionId });
  /** Resume in a terminal with the account picked. */
  const resume = async (providerId = "") => {
    setPickAccount(false);
    setBusy(true);
    try {
      const { cols, rows } = termSize();
      const info = await host<PtyInfo>("pty_open", { cwd, program: providerId ? null : "claude", args: ["--resume", sessionId], cols, rows, providerId: providerId || null });
      useApp.setState({ terms: [...useApp.getState().terms, info] });
      nav.push({ s: "terminal", id: info.id });
    } catch (e) {
      toastErr(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Screen title={title} sub={folderName(cwd)} right={<Btn size="sm" variant="primary" loading={busy || prov.loading} onClick={() => (prov.error ? toastErr(prov.error) : accounts.length > 1 ? setPickAccount(true) : claudeAsTerminal() ? void resume() : go(accounts[0]))}>Resume</Btn>}>
      <ResumeSheet open={pickAccount} onClose={() => setPickAccount(false)} accounts={accounts} cwd={cwd} sessionId={sessionId} onTerminal={(id) => void resume(id)} />
      <Seg value={mode} onChange={setMode} options={[{ value: "all", label: "Everything" }, { value: "chat", label: "Messages only" }]} />
      {!readonly && list.length > 0 && <Btn block onClick={() => void copy()}><Copy className="size-4" />Copy conversation</Btn>}
      {t.loading ? <Loading /> : t.error ? <ErrorBox error={t.error} /> : list.length === 0 ? <Empty title="Nothing to show" /> : (
        <div className="flex flex-col gap-2">
          {list.filter((b) => mode === "all" || b.kind !== "tool").map((b, i) => b.kind === "tool" ? (
            <div key={i} className="border-l-2 border-line py-0.5 pl-2.5 font-mono text-[11px] break-all text-muted">▸ {b.text}</div>
          ) : (
            <div key={i} className={clsx("selectable max-w-[92%] rounded-xl px-3 py-2 text-[13px] break-words whitespace-pre-wrap", b.kind === "me" ? "self-end bg-accent/15" : "bg-raised")}>
              {b.text.length > 2500 ? `${b.text.slice(0, 2500)}…` : b.text}
            </div>
          ))}
        </div>
      )}
      <div className="h-2" />
      {busy && <Spinner />}
    </Screen>
  );
}
