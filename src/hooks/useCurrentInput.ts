import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../services/api";
import type { InputProtocol, InputStatus, SideChangedEvent } from "../types";

const POLL_MS = 4000;
const SWITCH_SETTLE_MS = 750;

type Observation = {
  displayId: string;
  requestedProtocol: InputProtocol;
  input: InputStatus;
  pending: boolean;
};

export function useCurrentInput(displayId: string, protocol: InputProtocol, enabled: boolean) {
  const [observation, setObservation] = useState<Observation | null>(null);
  const [syncing, setSyncing] = useState(false);
  const refresh = useRef<(() => Promise<void>) | null>(null);

  useEffect(() => {
    setObservation(null);
    setSyncing(false);
    if (!displayId || !enabled) return;

    let disposed = false;
    let inFlight = false;
    let switchVersion = 0;
    let timer: number | undefined;

    function update(input: InputStatus | null, pending: boolean) {
      setObservation(input ? { displayId, requestedProtocol: protocol, input, pending } : null);
    }

    function schedule(delay: number) {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        timer = undefined;
        void read();
      }, delay);
    }

    async function read() {
      if (disposed || inFlight) return;
      window.clearTimeout(timer);
      timer = undefined;
      inFlight = true;
      setSyncing(true);
      const version = switchVersion;
      try {
        const input = await api.syncState({ displayId, protocol });
        if (!disposed && version === switchVersion) update(input, false);
      } catch {
        if (!disposed && version === switchVersion) update(null, false);
      } finally {
        inFlight = false;
        if (!disposed) {
          setSyncing(false);
          if (timer == null) schedule(version === switchVersion ? POLL_MS : 0);
        }
      }
    }

    const subscription = listen<SideChangedEvent>("side-changed", ({ payload }) => {
      if (disposed || payload.displayId !== displayId) return;
      // An older in-flight read must not undo a completed switch.
      switchVersion += 1;
      update(payload.input, true);
      schedule(SWITCH_SETTLE_MS);
    }).catch(() => undefined);

    refresh.current = read;
    void read();
    return () => {
      disposed = true;
      refresh.current = null;
      window.clearTimeout(timer);
      void subscription.then((off) => off?.());
    };
  }, [displayId, protocol, enabled]);

  const current = enabled && observation?.displayId === displayId && observation.requestedProtocol === protocol
    ? observation : null;
  return { current, syncing, syncNow: () => void refresh.current?.() };
}
