// How a schedule reads, for the window and the phone.
import type { AgentJobSchedule } from "../../lib/types";

const DAY = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/** "Every 30 min", "Every 2 h", "Daily at 09:00", "Weekdays at 09:00", "Mon, Thu at 18:30". */
export function scheduleText(s: AgentJobSchedule) {
  if (s.kind === "every") return s.minutes % 60 === 0 ? `Every ${s.minutes / 60 === 1 ? "hour" : `${s.minutes / 60} h`}` : `Every ${s.minutes} min`;
  const days = [...new Set(s.days)].sort();
  const which = !days.length || days.length === 7 ? "Daily" : days.join() === "1,2,3,4,5" ? "Weekdays" : days.join() === "6,7" ? "Weekends" : days.map((d) => DAY[d - 1]).join(", ");
  return `${which} at ${s.time}`;
}

/** "in 12 min", "in 3 h", "tomorrow 09:00", "Mon 09:00" for a time to come. */
export function whenNext(ms: number, now = Date.now()) {
  const mins = Math.round((ms - now) / 60_000);
  if (mins < 1) return "now";
  if (mins < 60) return `in ${mins} min`;
  const d = new Date(ms);
  const hm = d.toTimeString().slice(0, 5);
  if (mins < 12 * 60) return `in ${Math.round(mins / 60)} h (${hm})`;
  const today = new Date(now);
  const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
  if (d.toDateString() === today.toDateString()) return `today ${hm}`;
  if (d.toDateString() === tomorrow.toDateString()) return `tomorrow ${hm}`;
  return `${d.toLocaleDateString(undefined, { weekday: "short" })} ${hm}`;
}
