import { useEffect, useState } from "react";

import { commands, type OcSettings } from "@/bindings";
import { EndpointEditor, emptyEndpoint } from "@/components/EndpointEditor";
import { isTauri, unwrap } from "@/services/tauri";
import { toastError } from "@/utils/toastError";

interface Props {
  selected: string | null;
  disconnectOnStop: boolean;
  onDisconnectChange: (enabled: boolean) => void;
  onSelect: (id: string | null) => void;
  onEditingChange: (editing: boolean) => void;
}

export function ProfileVpnEndpoint({
  selected,
  disconnectOnStop,
  onDisconnectChange,
  onSelect,
  onEditingChange,
}: Props) {
  const [items, setItems] = useState<OcSettings[]>([]);
  const [editing, setEditing] = useState<OcSettings | null>(null);
  useEffect(() => {
    if (isTauri()) {
      void unwrap(commands.ocSettings()).then(setItems).catch(toastError);
    }
  }, []);
  const current = items.find((e) => e.id === selected);
  const edit = (endpoint: OcSettings | null) => {
    setEditing(endpoint);
    onEditingChange(endpoint !== null);
  };
  return (
    <section className="card space-y-4">
      <h2 className="text-sm font-semibold">OpenConnect</h2>
      <label className="block space-y-1">
        <span className="label">Connect VPN before SSH</span>
        <select
          className="input"
          disabled={!!editing}
          value={selected ?? ""}
          onChange={(e) => onSelect(e.target.value || null)}
        >
          <option value="">No VPN endpoint</option>
          {selected && !current && (
            <option value={selected}>Unavailable endpoint</option>
          )}
          {items.map((e) => (
            <option key={e.id} value={e.id}>
              {e.name} · {e.gateway.endpoint}
            </option>
          ))}
        </select>
      </label>
      {selected && (
        <label className="flex items-center gap-2 text-sm text-ink-300">
          <input
            type="checkbox"
            checked={disconnectOnStop}
            onChange={(event) => onDisconnectChange(event.target.checked)}
          />
          Disconnect the VPN when disconnecting this SSH profile
        </label>
      )}
      {editing ? (
        <>
          {editing.id && (
            <p className="text-sm text-ink-400">
              Changes apply to every profile using this endpoint.
            </p>
          )}
          <EndpointEditor
            initial={editing}
            onCancel={() => edit(null)}
            onSave={(value) => {
              setItems((all) =>
                editing.id
                  ? all.map((e) => (e.id === value.id ? value : e))
                  : [...all, value],
              );
              onSelect(value.id);
              edit(null);
            }}
          />
        </>
      ) : (
        <div className="flex items-center gap-2">
          <button
            className="btn-secondary"
            type="button"
            onClick={() => edit(emptyEndpoint)}
          >
            New endpoint
          </button>
          {current && (
            <button
              className="btn-ghost"
              type="button"
              onClick={() => edit(current)}
            >
              Edit endpoint
            </button>
          )}
        </div>
      )}
    </section>
  );
}
