import { useEffect, useState, type FormEvent } from "react";
import { useOutletContext } from "react-router-dom";
import { Cable, Unplug } from "lucide-react";
import toast from "react-hot-toast";

import { commands, type OcGateway, type OcSettings } from "@/bindings";
import { PhaseBadge } from "@/components/PhaseBadge";
import { SudoPasswordDialog } from "@/components/SudoPasswordDialog";
import type { useOpenConnectStatus } from "@/hooks/useOpenConnectStatus";
import { sudoService } from "@/services/sudo";
import { isTauri, unwrap } from "@/services/tauri";

const empty: OcSettings = {
  gateway: { endpoint: "", username: "", group: "" },
  remember_password: false,
  remember_second: false,
};

export function OpenConnectPage() {
  const { status, refresh } =
    useOutletContext<ReturnType<typeof useOpenConnectStatus>>();
  const [settings, setSettings] = useState(empty);
  const [saved, setSaved] = useState(empty);
  const [password, setPassword] = useState("");
  const [second, setSecond] = useState("");
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [prompt, setPrompt] = useState<{ hasSavedPassword: boolean } | null>(
    null,
  );
  const active = ["connecting", "connected", "stopping"].includes(status.phase);
  const locked = !ready || active || busy;

  useEffect(() => {
    let live = true;
    if (!isTauri()) {
      setError("Open the desktop app to configure your VPN.");
      return;
    }
    unwrap(commands.ocSettings())
      .then((value) => {
        if (live) {
          setSaved(value);
          setSettings(value);
          setReady(true);
        }
      })
      .catch((e) => {
        if (live) setError(String(e));
      });
    return () => {
      live = false;
    };
  }, []);

  const setGateway = (key: keyof OcGateway, value: string) => {
    setSettings({ ...empty, gateway: { ...settings.gateway, [key]: value } });
    setPassword("");
    setSecond("");
    setError("");
  };

  const apply = async (connect: boolean) => {
    try {
      const next = await unwrap(
        commands.ocApply(settings, password, second, connect),
      );
      setSettings(next);
      setSaved(next);
      if (connect || next.remember_password) setPassword("");
      if (connect || next.remember_second) setSecond("");
      if (!connect) toast.success("VPN settings saved");
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (locked) return;
    const connect =
      ((event.nativeEvent as SubmitEvent).submitter as HTMLButtonElement | null)
        ?.value !== "save";
    setBusy(true);
    setError("");
    try {
      if (connect) {
        const sudo = await sudoService.status();
        if (!sudo.cached) {
          if (sudo.nativePrompts) {
            if (!(await sudoService.authenticateInteractively())) {
              setBusy(false);
              return;
            }
          } else if (
            !(
              sudo.hasSavedPassword &&
              (await sudoService.authenticate(null, false).catch(() => false))
            )
          ) {
            setPrompt(sudo);
            return;
          }
        }
      }
      await apply(connect);
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };

  const disconnect = async () => {
    setBusy(true);
    setError("");
    try {
      await unwrap(commands.ocDisconnect());
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const sameGateway =
    settings.gateway.endpoint === saved.gateway.endpoint &&
    settings.gateway.username === saved.gateway.username &&
    settings.gateway.group === saved.gateway.group;
  const hasSavedPassword =
    sameGateway && saved.remember_password && settings.remember_password;
  const hasSavedSecond =
    sameGateway && saved.remember_second && settings.remember_second;
  return (
    <section className="max-w-2xl space-y-6">
      <header className="flex items-start justify-between gap-4">
        <div>
          <h1 className="text-2xl font-semibold">OpenConnect</h1>
          <p className="mt-1 text-sm text-ink-400">
            Connect to a Cisco AnyConnect VPN gateway.
          </p>
        </div>
        <PhaseBadge phase={status.phase} />
      </header>
      <form className="card space-y-5" onSubmit={(event) => void submit(event)}>
        <fieldset disabled={locked} className="space-y-4">
          <label className="block space-y-1">
            <span className="label">VPN endpoint</span>
            <input
              className="input"
              placeholder="https://vpn.example.com"
              required
              spellCheck={false}
              value={settings.gateway.endpoint}
              onChange={(e) => setGateway("endpoint", e.target.value)}
            />
          </label>
          <div className="grid gap-4 sm:grid-cols-2">
            <label className="block space-y-1">
              <span className="label">Username</span>
              <input
                className="input"
                autoComplete="username"
                required
                spellCheck={false}
                value={settings.gateway.username}
                onChange={(e) => setGateway("username", e.target.value)}
              />
            </label>
            <label className="block space-y-1">
              <span className="label">Authentication group (optional)</span>
              <input
                className="input"
                value={settings.gateway.group}
                onChange={(e) => setGateway("group", e.target.value)}
              />
            </label>
          </div>
          <label className="block space-y-1">
            <span className="label">VPN password</span>
            <input
              className="input"
              type="password"
              autoComplete="off"
              value={password}
              placeholder={hasSavedPassword ? "Saved in keychain" : ""}
              onChange={(e) => setPassword(e.target.value)}
            />
          </label>
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={settings.remember_password}
              onChange={(e) =>
                setSettings({
                  ...settings,
                  remember_password: e.target.checked,
                })
              }
            />
            Remember VPN password in keychain
          </label>
          <label className="block space-y-1">
            <span className="label">Second password / 2FA code</span>
            <input
              className="input"
              type="password"
              autoComplete="one-time-code"
              value={second}
              placeholder={
                hasSavedSecond
                  ? "Saved in keychain"
                  : "Enter if required by your gateway"
              }
              onChange={(e) => setSecond(e.target.value)}
            />
          </label>
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={settings.remember_second}
              onChange={(e) =>
                setSettings({ ...settings, remember_second: e.target.checked })
              }
            />
            Remember a reusable second password in keychain
          </label>
        </fieldset>
        {(error || status.message) && (
          <p role="alert" className="text-sm text-red-400">
            {error || status.message}
          </p>
        )}
        <div className="flex items-center gap-2">
          {active ? (
            <button
              className="btn-danger"
              type="button"
              disabled={busy || status.phase === "stopping"}
              onClick={() => void disconnect()}
            >
              <Unplug size={16} />
              Disconnect
            </button>
          ) : (
            <button
              className="btn-primary"
              type="submit"
              value="connect"
              disabled={locked || (!password && !hasSavedPassword)}
            >
              <Cable size={16} />
              Connect
            </button>
          )}
          <button
            className="btn-secondary"
            type="submit"
            value="save"
            disabled={locked}
          >
            Save settings
          </button>
        </div>
      </form>
      <SudoPasswordDialog
        open={prompt !== null}
        hasSavedPassword={prompt?.hasSavedPassword ?? false}
        onCancel={() => {
          setPrompt(null);
          setBusy(false);
        }}
        onAuthenticated={() => {
          setPrompt(null);
          void apply(true);
        }}
      />
    </section>
  );
}
