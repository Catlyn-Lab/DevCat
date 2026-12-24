// Which Claude Code runs a screen of this phone follows (`claude_attach` / `claude_detach`). The
// computer keeps that as a set, not a count, answers calls side by side (their order isn't kept) and
// arms its idle stop at each detach (remote/claude_chat.rs). A chat and the sub-agent page it opens
// replace each other: so a detach goes out only once no screen holds the run, after the screen that
// comes next had its say.
// No runtime imports: `pnpm mobile:check-claude` checks it with plain node.

/** `holdRun(runId)` holds a run while a screen follows it; what it returns lets go of it. */
export function runHolds(detach: (runId: string) => void, later: (f: () => void) => void = (f) => void setTimeout(f)) {
  const held = new Map<string, number>();
  return (runId: string): (() => void) => {
    held.set(runId, (held.get(runId) ?? 0) + 1);
    let done = false;
    return () => {
      if (done) return;
      done = true;
      const left = (held.get(runId) ?? 1) - 1;
      if (left > 0) return void held.set(runId, left);
      held.delete(runId);
      later(() => { if (!held.has(runId)) detach(runId); });
    };
  };
}
