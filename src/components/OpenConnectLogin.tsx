import FocusTrap from "focus-trap-react";
import { useEffect, useState, type FormEvent } from "react";
import { commands, type OcPrompt } from "@/bindings";
import { SudoPasswordDialog } from "@/components/SudoPasswordDialog";
import { isTauri, onTauri, unwrap } from "@/services/tauri";
import { sudoService } from "@/services/sudo";
import { toastError } from "@/utils/toastError";

export function OpenConnectLogin({
  standalone = false,
}: {
  standalone?: boolean;
}) {
  const [prompt, setPrompt] = useState<OcPrompt | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    let live = true;
    let sequence = 0;
    const sync = async () => {
      const current = ++sequence;
      const next = await commands.ocPending();
      if (live && current === sequence) setPrompt(next);
    };
    const refresh = () => {
      void sync().catch(toastError);
    };
    const listener = onTauri("openconnect-prompt", refresh);
    void listener.then(refresh);
    return () => {
      live = false;
      void listener.then((off) => off());
    };
  }, []);
  return (
    prompt && (
      <Login key={prompt.request_id} prompt={prompt} standalone={standalone} />
    )
  );
}

function Login({
  prompt,
  standalone,
}: {
  prompt: OcPrompt;
  standalone: boolean;
}) {
  const [password, setPassword] = useState("");
  const [second, setSecond] = useState("");
  const [busy, setBusy] = useState(false);
  const [adminDialog, setAdminDialog] = useState<boolean | null>(null);
  const [error, setError] = useState("");

  async function reply(cancelled: boolean) {
    try {
      await unwrap(
        commands.ocReply(
          prompt.request_id,
          cancelled,
          cancelled ? "" : password,
          cancelled ? "" : second,
        ),
      );
      setPassword("");
      setSecond("");
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      if (prompt.admin) {
        const sudo = await sudoService.status();
        if (!sudo.cached && sudo.nativePrompts) {
          if (!(await sudoService.authenticateInteractively())) {
            await reply(true);
            return;
          }
        } else if (
          !sudo.cached &&
          !(
            sudo.hasSavedPassword &&
            (await sudoService.authenticate(null, false).catch(() => false))
          )
        ) {
          setAdminDialog(sudo.hasSavedPassword);
          return;
        }
      }
      await reply(false);
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }

  if (adminDialog !== null)
    return (
      <SudoPasswordDialog
        open
        hasSavedPassword={adminDialog}
        onCancel={() => void reply(true)}
        onAuthenticated={() => void reply(false)}
      />
    );

  return (
    <FocusTrap
      focusTrapOptions={{
        escapeDeactivates: false,
        fallbackFocus: "#vpn-login",
        initialFocus: () =>
          document.querySelector<HTMLElement>(
            "#vpn-login input, #vpn-login button[type=submit]",
          )!,
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="vpn-login-title"
        className={
          standalone
            ? "h-screen overflow-y-auto"
            : "fixed inset-0 z-[120] flex items-center justify-center bg-black/60 p-6"
        }
        onKeyDown={(e) => {
          if (e.key === "Escape" && !busy) {
            e.preventDefault();
            void reply(true);
          }
        }}
      >
        <form
          id="vpn-login"
          tabIndex={-1}
          className={
            standalone
              ? "min-h-full space-y-4 p-6"
              : "card w-full max-w-md space-y-4 !bg-ink-950 light:!bg-white"
          }
          onSubmit={(e) => void submit(e)}
        >
          <div>
            <div className="label">OpenConnect</div>
            <h2 id="vpn-login-title" className="text-xl font-semibold">
              Connect to {prompt.name}
            </h2>
            <p className="mt-1 break-all text-sm text-ink-400">
              {prompt.gateway.username} · {prompt.gateway.endpoint}
            </p>
          </div>
          {prompt.password && (
            <label className="block space-y-1">
              <span className="label">VPN password</span>
              <input
                className="input"
                type="password"
                autoComplete="off"
                value={password}
                required
                disabled={busy}
                onChange={(e) => setPassword(e.target.value)}
              />
            </label>
          )}
          {prompt.second && (
            <label className="block space-y-1">
              <span className="label">
                Second password / 2FA code
                {!prompt.second_required && " (optional)"}
              </span>
              <input
                className="input"
                type="password"
                autoComplete="one-time-code"
                value={second}
                required={prompt.second_required}
                disabled={busy}
                onChange={(e) => setSecond(e.target.value)}
              />
            </label>
          )}
          {prompt.admin && (
            <p className="text-sm text-ink-400">
              Administrator approval is required to configure VPN routing.
            </p>
          )}
          {error && (
            <p role="alert" className="text-sm text-red-400">
              {error}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <button
              type="button"
              className="btn-secondary"
              disabled={busy}
              onClick={() => void reply(true)}
            >
              Cancel
            </button>
            <button type="submit" className="btn-primary" disabled={busy}>
              Connect
            </button>
          </div>
        </form>
      </div>
    </FocusTrap>
  );
}
