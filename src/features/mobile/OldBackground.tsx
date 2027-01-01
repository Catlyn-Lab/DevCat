// DevCat in the background (`devcat service install`) goes on with the version it was started with
// after an update, and phones talk to that one: what is new isn't there for them. Said where phones and
// bots are looked at, with a button that starts it again.
import clsx from "clsx";
import { RotateCw } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { Button, Dialog } from "../../components/ui";
import { errMsg } from "../../lib/api";
import { mobileApi } from "./api";
import { useMobile } from "./store";

export async function checkBackground() {
  const old = await mobileApi.backgroundOld().catch(() => null);
  useMobile.setState({ old });
}

export function OldBackground({ className }: { className?: string }) {
  const old = useMobile((s) => s.old);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => { void checkBackground(); }, []);
  if (!old) return null;
  const restart = async () => {
    setBusy(true);
    try {
      const still = await mobileApi.backgroundRestart();
      useMobile.setState({ old: still });
      if (still) toast.warning(`It runs again, but its program is still ${still.version}. Update the devcat program it was installed with.`);
      else toast.success("The background DevCat runs the new version now");
      setAsking(false);
    } catch (e) {
      toast.error(errMsg(e));
      void checkBackground();
    }
    setBusy(false);
  };
  return (
    <div className={clsx("flex flex-col items-start gap-2 bg-warn/10 px-3 py-2.5 text-xs", className)}>
      <span><b className="text-warn">Your phone talks to an older DevCat.</b> The one in the background of this computer is still {old.version}, from before the last update, so the phone doesn't see your bots and other new things.</span>
      {old.service ? <Button size="sm" onClick={() => setAsking(true)}><RotateCw className="size-3.5" />Restart it</Button> : <span className="text-muted">Stop the `devcat serve` you started in a terminal, and start it again.</span>}
      <Dialog open={asking} onClose={() => setAsking(false)} title="Restart the DevCat in the background?" width={440} footer={<><Button onClick={() => setAsking(false)}>Cancel</Button><Button variant="primary" loading={busy} onClick={() => void restart()}>Restart</Button></>}>
        <p className="text-[13px] text-muted">Phones and other computers lose their connection for a few seconds. Terminals and agents that were started from them through it end. This window, its terminals and your bots go on.</p>
      </Dialog>
    </div>
  );
}
