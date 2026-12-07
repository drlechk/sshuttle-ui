import { usesProfileSudo } from "@/services/tauri";
import { useEffect, useState } from "react";
import toast from "react-hot-toast";
import { Loader2, Power, RefreshCw, ShieldOff, Terminal } from "lucide-react";

import { ConfirmDialog } from "@/components/ConfirmDialog";
import { ConnectionHeatmap } from "@/components/ConnectionHeatmap";
import { LiveLogsPanel } from "@/components/LiveLogsPanel";
import { OrphanBanner } from "@/components/OrphanBanner";
import { PhaseBadge } from "@/components/PhaseBadge";
import { PreflightCard } from "@/components/PreflightCard";
import { RecentSessionsCard } from "@/components/RecentSessionsCard";
import { useProfileConnect } from "@/components/ProfileConnectProvider";
import { ThroughputCard } from "@/components/ThroughputCard";
import { useConnectionStatus } from "@/hooks/useConnectionStatus";
import { connectionService } from "@/services/connection";
import { useAppStore } from "@/store/appStore";
import { toastError } from "@/utils/toastError";

export function DashboardPage() {
  const profiles = useAppStore((s) => s.profiles);
  const settings = useAppStore((s) => s.settings);
  const connection = useAppStore((s) => s.connection);
  const reconnectState = useAppStore((s) => s.reconnect);
  const refreshConnection = useAppStore((s) => s.refreshConnection);
  const armReconnect = useAppStore((s) => s.armReconnect);
  const disarmReconnect = useAppStore((s) => s.disarmReconnect);
  const status = useConnectionStatus();

  const connectProfile = useProfileConnect();
  const setProfileSudo = useAppStore((s) => s.setProfileSudo);
  const [chosenId, setProfileId] = useState("");
  const selected = profiles.find((p) => p.id === chosenId)
    ?? profiles.find((p) => p.id === settings.default_profile_id)
    ?? profiles[0];
  const profileId = selected?.id ?? "";
  const [busy, setBusy] = useState(false);
  const [confirmTunnelAction, setConfirmTunnelAction] = useState<
    "disconnect" | "restart" | null
  >(null);

  const phase = connection?.phase ?? "idle";
  const active = status.isActive;
  // Whether the currently-selected profile is the one the tunnel is
  // running on. We use this to disable the Connect button (rather than
  // letting the user click and bounce on AlreadyRunning).
  const selectedIsActive = profileId.length > 0 && status.isProfileActive(profileId);
  // The user is trying to start a different profile while one is up.
  const blockedByOther =
    active && profileId.length > 0 && !selectedIsActive;

  const saveSudo = async (sudo: boolean) => {
    setBusy(true);
    try {
      await setProfileSudo(profileId, sudo);
    } catch (e) {
      toastError(e, "Could not save the profile’s sudo setting");
    } finally {
      setBusy(false);
    }
  };

  const connect = async () => {
    if (!profileId) {
      toast.error("Select a profile or create one under SSH Profiles.");
      return;
    }
    if (selectedIsActive) {
      toast(`Already connected to "${status.activeProfileName ?? "this profile"}".`, {
        icon: "✓",
      });
      return;
    }
    if (blockedByOther) {
      toast.error(
        `Already connected to "${status.activeProfileName ?? "another profile"}". Disconnect first.`,
      );
      return;
    }
    setBusy(true);
    try {
      if (!(await connectProfile(profileId))) return;
      if (settings.auto_reconnect) armReconnect(profileId);
      toast.success("Tunnel starting…");
      await refreshConnection();
    } catch (e) {
      toastError(e, "Failed to start tunnel");
    } finally {
      setBusy(false);
    }
  };

  const disconnect = async () => {
    setBusy(true);
    try {
      // Disarm before stopping so the supervisor doesn't immediately
      // schedule a retry on the resulting `disconnected` phase event.
      disarmReconnect();
      await connectionService.stop();
      toast.success("Disconnected");
      await refreshConnection();
    } catch (e) {
      toastError(e, "Disconnect failed");
    } finally {
      setBusy(false);
    }
  };

  const reconnect = async () => {
    setBusy(true);
    try {
      if (connection?.profile_id) {
        if (!(await connectProfile(connection.profile_id, "restart"))) return;
      } else {
        await connectionService.restart();
      }
      toast.success("Reconnecting…");
      await refreshConnection();
    } catch (e) {
      toastError(e, "Restart failed");
    } finally {
      setBusy(false);
    }
  };

  const runConfirmedTunnelAction = async () => {
    if (confirmTunnelAction === "disconnect") {
      setConfirmTunnelAction(null);
      await disconnect();
      return;
    }
    if (confirmTunnelAction === "restart") {
      setConfirmTunnelAction(null);
      await reconnect();
    }
  };

  return (
    <div className="animate-fade-in space-y-8">
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight text-ink-100 light:text-ink-900">
            Dashboard
          </h1>
          <p className="mt-1 max-w-xl text-sm text-ink-400 light:text-ink-600">
            Route traffic through sshuttle with profile-based tunnels. Status
            updates stream live from the sshuttle process.
          </p>
        </div>
        <PhaseBadge phase={phase} />
      </header>

      <OrphanBanner />

      <div className="grid gap-6 md:grid-cols-2">
        <ConnectionHeatmap />
        <PreflightCard profileId={profileId} />
      </div>

      <RecentSessionsCard />

      <div className="grid gap-6 lg:grid-cols-3">
        <section className="card lg:col-span-2 space-y-6">
          <div className="flex flex-wrap items-center gap-3">
            <label
              htmlFor="dashboard-profile"
              className="label block w-full sm:w-auto"
            >
              SSH profile
            </label>
            <select
              id="dashboard-profile"
              className="input max-w-md flex-1 font-mono text-sm"
              disabled={busy}
              value={profileId}
              onChange={(e) => setProfileId(e.target.value)}
            >
              <option value="">Select SSH profile…</option>
              {profiles.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.favorite ? "★ " : ""}
                  {p.name}
                  {p.tags.length ? ` · ${p.tags.join(", ")}` : ""}
                </option>
              ))}
            </select>
          </div>

          {selected && (
            <p className="text-sm text-ink-400">
              Target{" "}
              <span className="font-mono text-brand-300">
                {selected.config.username
                  ? `${selected.config.username}@${selected.config.host}`
                  : selected.config.host}
              </span>
              {selected.config.port ? `:${selected.config.port}` : ""}
            </p>
          )}

          {usesProfileSudo() && (
            <label className="flex cursor-pointer items-center gap-2 text-sm text-ink-300">
              <input
                type="checkbox"
                checked={selected?.config.sudo ?? false}
                disabled={busy || !selected}
                onChange={(e) => void saveSudo(e.target.checked)}
                aria-describedby="sudo-help"
                className="rounded border-ink-600 text-brand-500 focus:ring-brand-500"
              />
              Run sshuttle with sudo for this profile
              <span id="sudo-help" className="sr-only">
                Elevates the sshuttle process so it can install routing and
                firewall rules. You will be prompted for your administrator
                password if it is not already cached.
              </span>
            </label>
          )}

          <div className="flex flex-wrap gap-3">
            <button
              type="button"
              className="btn-primary inline-flex min-w-[140px] items-center gap-2"
              disabled={busy || selectedIsActive || blockedByOther}
              title={
                selectedIsActive
                  ? "Already connected to this profile"
                  : blockedByOther
                    ? `Already connected to "${status.activeProfileName ?? "another profile"}"`
                    : undefined
              }
              onClick={() => void connect()}
            >
              {busy && !active ? (
                <Loader2 className="size-4 animate-spin" />
              ) : (
                <Power className="size-4" />
              )}
              {selectedIsActive ? "Connected" : "Connect"}
            </button>
            <button
              type="button"
              className="btn-danger inline-flex min-w-[140px] items-center gap-2"
              disabled={busy || !active}
              onClick={() => setConfirmTunnelAction("disconnect")}
            >
              <ShieldOff className="size-4" />
              Disconnect
            </button>
            <button
              type="button"
              className="btn-secondary inline-flex items-center gap-2"
              disabled={busy || !active}
              onClick={() => setConfirmTunnelAction("restart")}
            >
              <RefreshCw className="size-4" />
              Restart
            </button>
          </div>

          {connection?.message && (
            <p className="rounded-lg border border-ink-800 bg-ink-900/80 px-3 py-2 text-sm text-ink-300 light:border-ink-200 light:bg-ink-50">
              {connection.message}
            </p>
          )}

          {blockedByOther && (
            <p className="rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-sm text-amber-200 light:border-amber-400/60 light:bg-amber-50 light:text-amber-900">
              Already connected to{" "}
              <span className="font-mono">
                {status.activeProfileName ?? "another profile"}
              </span>
              . Disconnect first to switch.
            </p>
          )}

          {reconnectState.supervised && reconnectState.status !== "idle" && (
            <ReconnectBanner />
          )}
        </section>

        <ThroughputCard />
      </div>

      <section className="card space-y-3">
        <div className="label flex items-center gap-2">
          <Terminal className="size-4" />
          Generated command
        </div>
        <pre className="max-h-48 overflow-auto rounded-lg border border-ink-800 bg-ink-950 p-4 font-mono text-xs leading-relaxed text-brand-200 light:border-ink-200 light:bg-white light:text-ink-900">
          {connection?.command_preview ??
            "When you connect, the exact sshuttle command line appears here. Edit routing and SSH options per profile under SSH Profiles."}
        </pre>
      </section>

      <LiveLogsPanel />

      <ConfirmDialog
        open={confirmTunnelAction !== null}
        title={
          confirmTunnelAction === "restart"
            ? "Restart tunnel?"
            : "Disconnect tunnel?"
        }
        description={
          confirmTunnelAction === "restart"
            ? "The sshuttle process will stop and start again. Active connections through the tunnel may drop briefly."
            : "This stops sshuttle and removes routing/firewall rules installed for this session."
        }
        confirmLabel={
          confirmTunnelAction === "restart" ? "Restart" : "Disconnect"
        }
        variant="danger"
        onCancel={() => setConfirmTunnelAction(null)}
        onConfirm={() => void runConfirmedTunnelAction()}
      />
    </div>
  );
}

/** Visual readout of the auto-reconnect state for the dashboard. */
function ReconnectBanner() {
  const reconnect = useAppStore((s) => s.reconnect);
  const max = useAppStore((s) => s.settings.max_reconnect_attempts);
  const [now, setNow] = useState<number>(Date.now());

  useEffect(() => {
    if (reconnect.status !== "scheduled") return;
    const id = window.setInterval(() => setNow(Date.now()), 250);
    return () => window.clearInterval(id);
  }, [reconnect.status]);

  const eta =
    reconnect.scheduledAt != null
      ? Math.max(0, Math.ceil((reconnect.scheduledAt - now) / 1000))
      : 0;

  const counter = max > 0 ? `${reconnect.attempts}/${max}` : `${reconnect.attempts}`;

  let label = "";
  switch (reconnect.status) {
    case "scheduled":
      label = `Reconnecting in ${eta}s · attempt ${counter}`;
      break;
    case "attempting":
      label = `Reconnecting now · attempt ${counter}`;
      break;
    case "given_up":
      label = "Auto-reconnect stopped";
      break;
    default:
      label = "";
  }

  if (!label) return null;

  return (
    <div className="flex items-center justify-between gap-3 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-sm text-amber-200 light:border-amber-400/60 light:bg-amber-50 light:text-amber-900">
      <div className="flex items-center gap-2">
        <Loader2
          className={
            reconnect.status === "scheduled" || reconnect.status === "attempting"
              ? "size-4 animate-spin"
              : "size-4"
          }
        />
        <span>{label}</span>
        {reconnect.reason && reconnect.status === "given_up" && (
          <span className="text-amber-300/70 light:text-amber-700">
            · {reconnect.reason}
          </span>
        )}
      </div>
    </div>
  );
}
