import { useEffect, useRef, useState } from "react";
import { api } from "../services/api";
import type { SharingSnapshot } from "../types";

export function useSharingSettings() {
  const [sharing, setSharing] = useState<SharingSnapshot | null>(null);
  const [saving, setSaving] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const mutating = useRef(false);
  const revision = useRef(0);

  // The main and settings pages use one cache. Skip background polling when
  // the window is hidden and don't let a stale read undo a successful change.
  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      const startedAt = revision.current;
      const current = () => live && !mutating.current && startedAt === revision.current;
      try {
        if (!document.hidden && !mutating.current) {
          const next = await api.sharingSettings();
          if (current()) {
            setSharing(next);
            setLoadError(null);
          }
        }
      } catch (cause) {
        if (current()) setLoadError(String(cause));
      } finally {
        if (live) timer = setTimeout(poll, 1100);
      }
    }
    void poll();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, []);

  async function update(action: () => Promise<SharingSnapshot>) {
    if (mutating.current) return;
    mutating.current = true;
    revision.current++;
    setSaving(true);
    setSaveError(null);
    try {
      setSharing(await action());
      setLoadError(null);
    } catch (cause) {
      setSaveError(String(cause));
    } finally {
      mutating.current = false;
      setSaving(false);
    }
  }

  return { sharing, saving, error: saveError ?? loadError, update };
}
