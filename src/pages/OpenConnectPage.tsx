import { useEffect, useState } from "react";
import { Link, useOutletContext } from "react-router-dom";
import { Cable, Plus } from "lucide-react";
import { commands, type OcSettings } from "@/bindings";
import { EndpointEditor, emptyEndpoint } from "@/components/EndpointEditor";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { PhaseBadge } from "@/components/PhaseBadge";
import type { useOpenConnectStatus } from "@/hooks/useOpenConnectStatus";
import { isTauri, unwrap } from "@/services/tauri";

export function OpenConnectPage() {
  const { status, refresh, runtime } =
    useOutletContext<ReturnType<typeof useOpenConnectStatus>>();
  const [items, setItems] = useState<OcSettings[]>([]);
  const [editing, setEditing] = useState<OcSettings | null>(null);
  const [removing, setRemoving] = useState<OcSettings | null>(null);
  const [connecting, setConnecting] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState("");
  const active = ["connecting", "connected", "stopping"].includes(status.phase);
  useEffect(() => {
    if (!isTauri()) {
      setError("Open the desktop app to configure your VPN.");
      return;
    }
    let live = true;
    unwrap(commands.ocSettings())
      .then((all) => {
        if (live) {
          setItems(all);
          setReady(true);
          if (!all.length) setEditing(emptyEndpoint);
        }
      })
      .catch((e) => {
        if (live) setError(String(e));
      });
    return () => {
      live = false;
    };
  }, []);

  async function connect(id: string) {
    setConnecting(id);
    setError("");
    try {
      await unwrap(commands.ocConnect(id));
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setConnecting(null);
    }
  }

  async function remove() {
    if (!removing) return;
    try {
      await unwrap(commands.ocDelete(removing.id));
      setItems(items.filter((e) => e.id !== removing.id));
    } catch (e) {
      setError(String(e));
    } finally {
      setRemoving(null);
    }
  }

  return (
    <section className="max-w-3xl space-y-5">
      <header className="flex items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-semibold">OpenConnect</h1>
          <p className="mt-1 text-sm text-ink-400">
            Cisco AnyConnect VPN endpoints{runtime && ` · ${runtime}`}
          </p>
        </div>
        <button
          className="btn-secondary"
          disabled={!ready || editing !== null}
          onClick={() => {
            setError("");
            setEditing(emptyEndpoint);
          }}
        >
          <Plus size={16} />
          Add endpoint
        </button>
      </header>
      {(error || status.message) && (
        <p role="alert" className="text-sm text-red-400">
          {error || status.message}{" "}
          <Link className="underline" to="/logs?source=openconnect">View VPN logs</Link>
        </p>
      )}
      {items.map((item) => {
        const current = item.id === status.endpoint_id;
        const running = current && active;
        return (
          <article
            className="card flex flex-wrap items-center justify-between gap-4"
            key={item.id}
          >
            <div className="min-w-0">
              <div className="flex items-center gap-2">
                <h2 className="font-semibold">{item.name}</h2>
                {current && <PhaseBadge phase={status.phase} compact />}
              </div>
              <p className="mt-1 break-all text-sm text-ink-400">
                {item.gateway.username} · {item.gateway.endpoint}
              </p>
            </div>
            <div className="flex flex-wrap gap-2">
              {running ? (
                <button
                  className="btn-danger"
                  disabled={status.phase === "stopping"}
                  onClick={() => {
                    setError("");
                    void unwrap(commands.ocDisconnect()).catch((e) =>
                      setError(String(e)),
                    );
                  }}
                >
                  Disconnect
                </button>
              ) : (
                <button
                  className="btn-primary"
                  disabled={active || !!connecting || editing !== null}
                  onClick={() => void connect(item.id)}
                >
                  <Cable size={16} />
                  Connect
                </button>
              )}
              <button
                className="btn-secondary"
                disabled={running || !!connecting || editing !== null}
                onClick={() => {
                  setError("");
                  setEditing(item);
                }}
              >
                Edit
              </button>
              <button
                className="btn-ghost"
                disabled={running || !!connecting || editing !== null}
                onClick={() => {
                  setError("");
                  setRemoving(item);
                }}
              >
                Delete
              </button>
            </div>
          </article>
        );
      })}
      {editing && (
        <EndpointEditor
          key={editing.id}
          initial={editing}
          onCancel={() => setEditing(null)}
          onSave={(value) => {
            setItems((all) =>
              editing.id
                ? all.map((e) => (e.id === value.id ? value : e))
                : [...all, value],
            );
            setEditing(null);
            setError("");
          }}
        />
      )}
      <ConfirmDialog
        open={!!removing}
        title={`Delete ${removing?.name}?`}
        description="This removes the endpoint and its saved VPN credentials."
        variant="danger"
        confirmLabel="Delete"
        onCancel={() => setRemoving(null)}
        onConfirm={remove}
      />
    </section>
  );
}
