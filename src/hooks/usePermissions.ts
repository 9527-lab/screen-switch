import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../services/api";
import type { PermissionCheck } from "../types";

const NETWORK_OPT_IN = "screenswitch.permission-check-local-network";

export function usePermissions(input?: boolean, clipboard?: boolean, diagnostics?: boolean) {
  const [checks, setChecks] = useState<PermissionCheck[] | null>(null);
  const [checking, setChecking] = useState(false);
  const [failed, setFailed] = useState(false);
  const [networkOptIn, setNetworkOptIn] = useState(() => {
    try {
      return localStorage.getItem(NETWORK_OPT_IN) === "true";
    } catch {
      return false;
    }
  });
  const allowNetworkCheck = useRef(networkOptIn);
  const requestRefresh = useRef<(interactive?: boolean) => void>(() => {});

  useEffect(() => {
    let active = true;
    let pending = false;
    let running = false;
    let interactive = false;
    let timer: number | undefined;

    async function refresh(showProgress = false) {
      window.clearTimeout(timer);
      if (!active || document.hidden) return;
      if (showProgress) setChecking(true);
      interactive ||= showProgress;
      if (running) {
        pending = true;
        return;
      }
      running = true;
      try {
        const next = await api.permissionStatus(allowNetworkCheck.current);
        if (active && !pending) {
          setChecks(next);
          setFailed(false);
        }
      } catch {
        if (active && !pending) setFailed(true);
      } finally {
        running = false;
        if (active) {
          if (pending) {
            pending = false;
            void refresh(interactive);
          } else {
            setChecking(false);
            interactive = false;
            timer = window.setTimeout(refresh, 5000);
          }
        }
      }
    }

    const onReturn = () => {
      void refresh();
    };
    requestRefresh.current = refresh;
    const completed = listen("permission-guide-completed", onReturn, { target: "main" }).catch(
      () => undefined,
    );
    window.addEventListener("focus", onReturn);
    document.addEventListener("visibilitychange", onReturn);
    return () => {
      active = false;
      void completed.then((off) => off?.()).catch(() => undefined);
      window.clearTimeout(timer);
      window.removeEventListener("focus", onReturn);
      document.removeEventListener("visibilitychange", onReturn);
    };
  }, []);

  // Refresh when a feature is toggled on either computer. Keep the previous
  // result visible while checks run, including when navigating between pages.
  useEffect(() => {
    requestRefresh.current();
  }, [input, clipboard, diagnostics]);

  const recheck = useCallback((includeNetwork: boolean) => {
    if (includeNetwork && !allowNetworkCheck.current) {
      allowNetworkCheck.current = true;
      setNetworkOptIn(true);
      // Store consent to check, not the result: actual access may be revoked.
      try {
        localStorage.setItem(NETWORK_OPT_IN, "true");
      } catch {
        /* session only */
      }
    }
    requestRefresh.current(true);
  }, []);

  return { checks, checking, failed, networkOptIn, recheck };
}
