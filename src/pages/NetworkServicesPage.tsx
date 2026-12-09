import { useEffect, useState } from "react";
import { Copy } from "lucide-react";
import toast from "react-hot-toast";

import { commands, type NetworkServices } from "@/bindings";
import { isTauri, unwrap } from "@/services/tauri";
import { toastError } from "@/utils/toastError";

const messages = {
  idle: "Connect an SSH profile with Bonjour discovery enabled.",
  disabled: "Enable Bonjour discovery in the SSH profile’s DNS settings, then reconnect.",
  waiting: "Waiting for the first Bonjour service list from the Gatekeeper…",
  unavailable: "The Bonjour service list from the Gatekeeper is currently unavailable.",
  ready: "No Bonjour services found on this profile’s routes.",
  loading: "Loading network services…",
  error: "Couldn’t load the service list. Retrying…",
};

const serviceTypes: Record<string, string> = {
  "_smb._tcp": "File sharing (SMB)",
  "_ipp._tcp": "Printer (IPP)",
  "_ipps._tcp": "Printer (IPPS)",
  "_pdl-datastream._tcp": "Printer (RAW)",
  "_http._tcp": "Web (HTTP)",
  "_https._tcp": "Web (HTTPS)",
};

export default function NetworkServicesPage() {
  const [snapshot, setSnapshot] = useState<NetworkServices | { status: "loading" | "error" }>({ status: "loading" });

  useEffect(() => {
    if (!isTauri()) {
      setSnapshot({ status: "idle" });
      return;
    }
    let disposed = false;
    let timer: number;
    async function refresh() {
      try {
        const next = await unwrap(commands.networkServices());
        if (!disposed) setSnapshot(next);
      } catch {
        if (!disposed) setSnapshot({ status: "error" });
      }
      if (!disposed) timer = window.setTimeout(refresh, 2000);
    }
    void refresh();
    return () => {
      disposed = true;
      window.clearTimeout(timer);
    };
  }, []);

  const services = snapshot.status === "ready" ? snapshot.services : [];
  return (
    <div className="animate-fade-in space-y-6">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight text-ink-100 light:text-ink-900">Network Services</h1>
        <p className="mt-1 text-sm text-ink-400">Bonjour services on the connected SSH profile’s routes.</p>
      </header>
      <section className="card">
        {services.length === 0 ? (
          <p role="status" className="text-sm">{messages[snapshot.status]}</p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <caption className="sr-only">Discovered Bonjour services and their connection addresses</caption>
              <thead className="text-ink-400">
                <tr>{["Service", "Type", "Connection address"].map((label) => (
                  <th key={label} scope="col" className="pb-2 pr-4 font-medium">{label}</th>
                ))}</tr>
              </thead>
              <tbody className="divide-y divide-ink-800 light:divide-ink-200">
                {services.map(({ name, regtype, address }) => (
                  <tr key={regtype + "/" + name}>
                    <th scope="row" className="break-words py-3 pr-4 font-medium">{name}</th>
                    <td className="py-3 pr-4">{serviceTypes[regtype] ?? regtype}</td>
                    <td className="py-3">
                      <div className="flex items-center justify-between gap-2">
                        <code className="select-all break-all">{address}</code>
                        <button
                          type="button"
                          className="btn-ghost shrink-0 p-1.5"
                          aria-label={`Copy address for ${name}`}
                          title="Copy address"
                          onClick={() => void navigator.clipboard.writeText(address)
                            .then(() => toast.success("Address copied."), toastError)}
                        >
                          <Copy className="size-4" />
                        </button>
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
