import { useEffect, useMemo, useRef } from "react";
import { useNavigate } from "react-router-dom";

import { onTauri, safeInvoke } from "@/services/tauri";
import { useAppStore } from "@/store/appStore";
import type { ConnectionPhase, Profile } from "@/types";
import { toastError } from "@/utils/toastError";

interface TrayProfilePayload {
  id: string;
  name: string;
  favorite: boolean;
}

interface TrayStatePayload {
  phase: ConnectionPhase | "";
  activeProfileId: string | null;
  activeProfileName: string | null;
  bytesIn: number | null;
  bytesOut: number | null;
  profiles: TrayProfilePayload[];
}

/**
 * Push the current React app state to the system tray. The Rust side
 * updates the existing native menu items, tooltip, and icon. Debounce
 * throughput updates while applying connection and profile changes immediately.
 */
export function useTraySync(): void {
  const profiles = useAppStore((s) => s.profiles);
  const phase = useAppStore((s) => s.connection?.phase ?? "idle") as ConnectionPhase;
  const activeProfileId = useAppStore(
    (s) => s.connection?.profile_id ?? null,
  );
  const activeProfileName = useAppStore(
    (s) => s.connection?.profile_name ?? null,
  );
  const stats = useAppStore((s) => s.stats);
  const navigate = useNavigate();
  const navRef = useRef(navigate);
  navRef.current = navigate;

  // Build payload — memoized so identity-stable while inputs are stable.
  const payload = useMemo<TrayStatePayload>(
    () => ({
      phase: phase ?? "idle",
      activeProfileId,
      activeProfileName,
      bytesIn: stats?.bytes_in ?? null,
      bytesOut: stats?.bytes_out ?? null,
      profiles: profiles.map((p: Profile) => ({
        id: p.id,
        name: p.name,
        favorite: p.favorite,
      })),
    }),
    [phase, activeProfileId, activeProfileName, stats, profiles],
  );

  // Debounce when only stats changed: stats arrive every ~2s.
  const pendingRef = useRef<number | null>(null);
  const lastSentRef = useRef<TrayStatePayload | null>(null);

  useEffect(() => {
    const last = lastSentRef.current;
    const onlyStatsChanged =
      last !== null &&
      last.phase === payload.phase &&
      last.activeProfileId === payload.activeProfileId &&
      last.activeProfileName === payload.activeProfileName &&
      last.profiles.length === payload.profiles.length &&
      last.profiles.every(
        (p, i) =>
          p.id === payload.profiles[i].id &&
          p.name === payload.profiles[i].name &&
          p.favorite === payload.profiles[i].favorite,
      );

    const flush = () => {
      lastSentRef.current = payload;
      void safeInvoke<void>("update_tray", { state: payload });
    };

    if (onlyStatsChanged) {
      if (pendingRef.current != null) window.clearTimeout(pendingRef.current);
      pendingRef.current = window.setTimeout(flush, 1500);
    } else {
      if (pendingRef.current != null) {
        window.clearTimeout(pendingRef.current);
        pendingRef.current = null;
      }
      flush();
    }
  }, [payload]);

  useEffect(() => {
    const settings = onTauri<void>("tray:settings", () => navRef.current("/settings"));
    const disconnect = onTauri<void>("tray:disconnect-profile", () => useAppStore.getState().disarmReconnect());
    const vpnDisconnect = onTauri<string>("vpn:manual-disconnect", (endpointId) => {
      const state = useAppStore.getState();
      const profile = state.profiles.find((item) => item.id === state.reconnect.profileId);
      if (profile?.config.vpnEndpointId === endpointId) state.disarmReconnect();
    });
    const errors = onTauri<{ title: string; message: string }>("tray:error", (error) =>
      toastError(new Error(error.message), error.title),
    );
    return () => {
      void settings.then((unlisten) => unlisten());
      void disconnect.then((unlisten) => unlisten());
      void vpnDisconnect.then((unlisten) => unlisten());
      void errors.then((unlisten) => unlisten());
    };
  }, []);
}
