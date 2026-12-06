import { useEffect, useState } from "react";
import { api } from "../services/api";
import type { LanPanel } from "../types";

// Keep existing devices in place when a newly discovered ID sorts ahead of them.
function orderDevices(previous: LanPanel | null, next: LanPanel): LanPanel {
  const unseen = new Map(next.devices.map((device) => [device.id, device]));
  const retained =
    previous?.devices.flatMap(({ id }) => {
      const device = unseen.get(id);
      unseen.delete(id);
      return device ? [device] : [];
    }) ?? [];
  return { ...next, devices: [...retained, ...unseen.values()] };
}

export function useLanPanel(active: boolean) {
  // Retain the last successful snapshot when leaving the switch page, or if
  // polling fails. Only an actual presence update should change the link color.
  const [panel, setPanel] = useState<LanPanel | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);

  useEffect(() => {
    if (!active) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        if (!document.hidden) {
          const next = await api.lanPanel();
          if (live) {
            setPanel((previous) => orderDevices(previous, next));
            setScanError(null);
          }
        }
      } catch (error) {
        if (live) setScanError(String(error));
      } finally {
        if (live) timer = setTimeout(poll, 950);
      }
    }
    void poll();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [active]);

  return { panel, scanError };
}
