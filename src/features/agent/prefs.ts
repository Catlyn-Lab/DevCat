// How a DevCat Agent chat shows the steps of the turn that's running (per computer, localStorage;
// shared by all DevCat windows, like the tab layout): each on its own row with its result, or folded
// into one line as a finished turn is.
import { create } from "zustand";

export type StepsView = "expanded" | "compact";
const KEY = "devcat.agent.steps";

function load(): StepsView {
  try {
    return localStorage.getItem(KEY) === "compact" ? "compact" : "expanded";
  } catch {
    return "expanded";
  }
}

export const useStepsView = create<{ steps: StepsView; set: (steps: StepsView) => void }>((set) => ({
  steps: load(),
  set: (steps) => {
    set({ steps });
    try { localStorage.setItem(KEY, steps); } catch { /* private mode */ }
  },
}));

window.addEventListener("storage", (e) => { if (e.key === KEY) useStepsView.setState({ steps: load() }); });
