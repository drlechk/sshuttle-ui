import { useCallback, useEffect, useRef, useState } from "react";

import { commands, type OcStatus } from "@/bindings";
import { isTauri, isWindowsDesktop, onTauri } from "@/services/tauri";

export function useOpenConnectStatus() {
  const [status, setStatus] = useState<OcStatus>({
    phase: "idle",
    endpoint_id: null,
    message: null,
  });
  const sequence = useRef(0);
  const refresh = useCallback(async () => {
    if (!isTauri() || isWindowsDesktop()) return;
    const request = ++sequence.current;
    const next = await commands.ocStatus();
    if (request === sequence.current) setStatus(next);
  }, []);
  useEffect(() => {
    if (!isTauri() || isWindowsDesktop()) return;
    let live = true;
    const update = () => {
      if (live) void refresh().catch(() => {});
    };
    const listener = onTauri("openconnect-changed", update);
    void listener.then(update);
    return () => {
      live = false;
      void listener.then((unlisten) => unlisten());
    };
  }, [refresh]);
  return { status, refresh };
}
