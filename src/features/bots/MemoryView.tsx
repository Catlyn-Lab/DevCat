// The project's memory: what every bot and coding agent of the project knows (features/memory).
import { Brain, MonitorSmartphone } from "lucide-react";
import { useEffect, useState } from "react";
import { Button, Spinner } from "../../components/ui";
import { api, errMsg } from "../../lib/api";
import { openMemory } from "../memory/MemoryDialog";
import { useMemoryChanged } from "../memory/OtherComputers";

type List = Awaited<ReturnType<typeof api.memoryList>>;
export function MemoryView({ folder, project }: { folder: string; project: string }) {
  const [all, setAll] = useState<List | null>(null);
  const [key, setKey] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const tick = useMemoryChanged();
  useEffect(() => {
    let live = true;
    Promise.all([api.memoryList(), api.memoryPlace(folder)]).then(([l, p]) => { if (live) { setAll(l); setKey(JSON.stringify(p)); } }, (e) => { if (live) setError(errMsg(e)); });
    return () => { live = false; };
  }, [folder, tick]);
  const mine = all?.find((x) => JSON.stringify(x.place) === key);
  return (
    <div className="h-full overflow-y-auto px-4">
      <div className="mx-auto flex max-w-[740px] flex-col gap-4 py-5">
        <div><div className="font-medium">What everyone on {project} knows</div><div className="text-xs text-muted">One memory for you, the Admin, every bot and your coding agents. A bot writes down what it learns, and the others know it the next time they start.</div></div>
        {error ? <span className="text-danger">{error}</span> : !all ? <Spinner /> : !mine?.memories.length ? (
          <div className="flex flex-col items-center gap-2 py-8 text-center text-xs text-faint"><Brain className="size-6" />Nothing yet. Tell a bot something worth remembering, like "remember: we deploy on Tuesdays".</div>
        ) : (
          <div className="flex flex-col">{mine.memories.map((m) => <button key={m.name} onClick={() => openMemory("memories", folder)} className="flex flex-col border-b border-line/60 py-2 text-left last:border-0 hover:bg-hover"><span>{m.description || m.name}</span><span className="text-[11px] text-faint">{m.name}</span></button>)}</div>
        )}
        <div className="flex gap-2"><Button onClick={() => openMemory("memories", folder)}><Brain className="size-3.5" />Open the memory</Button><Button onClick={() => openMemory("computers", folder)}><MonitorSmartphone className="size-3.5" />Share it with my other computers</Button></div>
        <span className="text-[11px] text-faint">Passwords and keys that DevCat recognises are taken out before a memory is saved.</span>
      </div>
    </div>
  );
}
