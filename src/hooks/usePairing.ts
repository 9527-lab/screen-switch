import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../services/api";
import type { PairingSnapshot } from "../types";

export function usePairing() {
  const [pairing, setPairing] = useState<PairingSnapshot | null>(null);
  useEffect(() => {
    let disposed = false;
    let updated = false;
    const subscription = listen<PairingSnapshot>(
      "pairing-changed",
      ({ payload }) => {
        if (disposed) return;
        updated = true;
        setPairing(payload);
      },
      { target: "main" },
    ).catch(() => undefined);
    void subscription
      .then(() => api.pairingState())
      .then((initial) => {
        if (!disposed && !updated) setPairing(initial);
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      void subscription.then((off) => off?.());
    };
  }, []);
  return pairing;
}
