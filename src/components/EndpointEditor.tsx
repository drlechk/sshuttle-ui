import { useState, type FormEvent } from "react";
import { commands, type OcSettings } from "@/bindings";
import { unwrap } from "@/services/tauri";

export const emptyEndpoint: OcSettings = {
  id: "",
  name: "",
  gateway: { endpoint: "", username: "", group: "" },
  require_second: true,
  remember_password: false,
  remember_second: false,
};

export function EndpointEditor({
  initial,
  onSave,
  onCancel,
}: {
  initial: OcSettings;
  onSave: (value: OcSettings) => void;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState({
    ...initial,
    require_second: initial.require_second ?? initial.remember_second,
  });
  const [password, setPassword] = useState("");
  const [second, setSecond] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const same =
    draft.gateway.endpoint === initial.gateway.endpoint &&
    draft.gateway.username === initial.gateway.username &&
    draft.gateway.group === initial.gateway.group;
  async function save(e: FormEvent) {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      onSave(await unwrap(commands.ocSave(draft, password, second)));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }
  return (
    <form className="card space-y-4" onSubmit={(e) => void save(e)}>
      <h2 className="font-semibold">
        {initial.id ? "Edit endpoint" : "New endpoint"}
      </h2>
      <fieldset disabled={busy} className="space-y-4">
        <label className="block space-y-1">
          <span className="label">Name</span>
          <input
            className="input"
            value={draft.name}
            required
            onChange={(e) => setDraft({ ...draft, name: e.target.value })}
          />
        </label>
        {(["endpoint", "username", "group"] as const).map((field) => (
          <label key={field} className="block space-y-1">
            <span className="label">
              {
                {
                  endpoint: "VPN endpoint",
                  username: "Username",
                  group: "Authentication group (optional)",
                }[field]
              }
            </span>
            <input
              className="input"
              required={field !== "group"}
              spellCheck={false}
              placeholder={
                field === "endpoint" ? "https://vpn.example.com" : undefined
              }
              value={draft.gateway[field]}
              onChange={(e) => {
                setDraft({
                  ...draft,
                  gateway: { ...draft.gateway, [field]: e.target.value },
                });
                setPassword("");
                setSecond("");
              }}
            />
          </label>
        ))}
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={draft.remember_password}
            onChange={(e) =>
              setDraft({ ...draft, remember_password: e.target.checked })
            }
          />
          Remember VPN password in keychain
        </label>
        {draft.remember_password && (
          <label className="block space-y-1">
            <span className="label">VPN password</span>
            <input
              className="input"
              type="password"
              autoComplete="off"
              required={!same || !initial.remember_password}
              placeholder={
                same && initial.remember_password
                  ? "Saved in keychain"
                  : undefined
              }
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          </label>
        )}
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={draft.require_second}
            onChange={(e) =>
              setDraft({
                ...draft,
                require_second: e.target.checked,
                remember_second: e.target.checked && draft.remember_second,
              })
            }
          />
          Gateway requires a second password or 2FA code
        </label>
        {draft.require_second && (
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={draft.remember_second}
              onChange={(e) =>
                setDraft({ ...draft, remember_second: e.target.checked })
              }
            />
            Remember a reusable second password in keychain
          </label>
        )}
        {draft.remember_second && (
          <label className="block space-y-1">
            <span className="label">Reusable second password</span>
            <input
              className="input"
              type="password"
              autoComplete="off"
              required={!same || !initial.remember_second}
              placeholder={
                same && initial.remember_second
                  ? "Saved in keychain"
                  : undefined
              }
              value={second}
              onChange={(e) => setSecond(e.target.value)}
            />
          </label>
        )}
      </fieldset>
      {error && (
        <p role="alert" className="text-sm text-red-400">
          {error}
        </p>
      )}
      <div className="flex gap-2">
        <button className="btn-primary" disabled={busy}>
          Save endpoint
        </button>
        <button
          type="button"
          className="btn-secondary"
          disabled={busy}
          onClick={onCancel}
        >
          Cancel
        </button>
      </div>
    </form>
  );
}
