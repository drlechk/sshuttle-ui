import { hasOpenConnect, productName } from "@/edition";
import { open } from "@tauri-apps/plugin-shell";
import { useOutletContext } from "react-router-dom";
import type { useOpenConnectStatus } from "@/hooks/useOpenConnectStatus";
import { useCallback, useEffect, useState } from "react";
import toast from "react-hot-toast";

import type { EnvironmentReport } from "@/types";
import { aboutService } from "@/services/about";
import { systemService } from "@/services/system";
import { toastError } from "@/utils/toastError";

export function AboutPage() {
  const { runtime } = useOutletContext<ReturnType<typeof useOpenConnectStatus>>();
  const [env, setEnv] = useState<EnvironmentReport | null>(null);
  const [checksums, setChecksums] = useState<Awaited<ReturnType<typeof aboutService.runtimeChecksums>>>([]);
  const [versionBusy, setVersionBusy] = useState(true);
  const [version, setVersion] = useState<Awaited<
    ReturnType<typeof aboutService.versionInfo>
  > | null>(null);

  const [supportBusy, setSupportBusy] = useState(false);

  const loadVersion = useCallback(async () => {
    setVersionBusy(true);
    try {
      const [v, e, files] = await Promise.all([
        aboutService.versionInfo(),
        systemService.environment(),
        aboutService.runtimeChecksums(),
      ]);
      setVersion(v);
      setEnv(e);
      setChecksums(files);
    } catch (err) {
      toastError(err);
    } finally {
      setVersionBusy(false);
    }
  }, []);

  useEffect(() => {
    void loadVersion();
  }, [loadVersion]);

  const copySupportBundle = async () => {
    setSupportBusy(true);
    try {
      const bundle = await aboutService.generateSupportBundle();
      const text = JSON.stringify(bundle, null, 2);
      await navigator.clipboard.writeText(text);
      toast.success("Support bundle copied to the clipboard.");
    } catch (err) {
      toastError(err);
    } finally {
      setSupportBusy(false);
    }
  };

  const downloadSupportBundle = async () => {
    setSupportBusy(true);
    try {
      const bundle = await aboutService.generateSupportBundle();
      const text = JSON.stringify(bundle, null, 2);
      const blob = new Blob([text], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `sshuttle-ui-support-${bundle.generatedAt.slice(0, 19).replace(/:/g, "-")}.json`;
      a.rel = "noopener";
      a.click();
      URL.revokeObjectURL(url);
      toast.success("Support bundle downloaded.");
    } catch (err) {
      toastError(err);
    } finally {
      setSupportBusy(false);
    }
  };

  const releaseUrl = `https://github.com/drlechk/sshuttle-ui/releases/tag/v${version?.version}`;

  return (
    <div className="animate-fade-in space-y-8">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight text-ink-100 light:text-ink-900">
          About
        </h1>
        <p className="mt-1 text-sm text-ink-400">
          Version details and local support bundle export.
        </p>
      </header>

      <section className="card space-y-4 text-sm">
        <h2 className="text-sm font-semibold text-ink-200">{productName}</h2>
        {versionBusy && (
          <p className="text-ink-500">Loading version information…</p>
        )}
        {!versionBusy && version && (
          <dl className="grid gap-3 sm:grid-cols-2">
            <div>
              <dt className="text-ink-500">App version</dt>
              <dd className="font-mono text-ink-100">{version.version}</dd>
            </div>
            <div>
              <dt className="text-ink-500">Commit</dt>
              <dd className="font-mono text-ink-100">
                {version.commitHash ?? "—"}
              </dd>
            </div>
            <div>
              <dt className="text-ink-500">Build</dt>
              <dd className="font-mono text-ink-100">
                {version.buildProfile}
              </dd>
            </div>
            <div>
              <dt className="text-ink-500">Tauri</dt>
              <dd className="font-mono text-ink-100">
                {version.tauriVersion}
              </dd>
            </div>
            {hasOpenConnect && (
              <div>
                <dt className="text-ink-500">OpenConnect runtime</dt>
                <dd className="font-mono text-ink-100">{runtime ?? "—"}</dd>
              </div>
            )}
            {env && (
              <>
                <div>
                  <dt className="text-ink-500">OS / arch</dt>
                  <dd className="font-mono text-ink-100">
                    {env.os} / {env.arch}
                  </dd>
                </div>
                <div className="sm:col-span-2">
                  <dt className="text-ink-500">{env.sshuttle_bundled ? "Bundled sshuttle version" : "sshuttle version"}</dt>
                  <dd className="font-mono text-ink-100">
                    {env.sshuttle_version ?? "—"}
                  </dd>
                </div>
              </>
            )}
          </dl>
        )}
      </section>

      {version && env && (
        <section className="card space-y-4 text-sm">
          <h2 className="font-semibold text-ink-200">Runtime checksums (SHA-256)</h2>
          <dl className="space-y-3">
            {checksums.map((file) => (
              <div key={file.name}>
                <dt className="font-medium text-ink-200">{file.name}</dt>
                {file.path && <dd className="break-all font-mono text-xs text-ink-400">{file.path}</dd>}
                <dd className="select-all break-all font-mono text-ink-100">
                  {file.sha256 ?? (file.path ? "Could not read file" : "File not found")}
                </dd>
              </div>
            ))}
          </dl>
          <p className="text-ink-400">
            {env.sshuttle_bundled
              ? <>Compare the entries for your installer and architecture in <code>runtime-SHA256SUMS.txt</code> on the release page. The file also lists the bundled Python modules and libraries.</>
              : "For system-installed tools, compare each file with the same version from your package provider. App release checksums cover the bundled files."}
          </p>
          <a
            className="text-brand-400 underline"
            href={releaseUrl}
            onClick={(event) => {
              event.preventDefault();
              void open(releaseUrl).catch(toastError);
            }}
          >
            View release v{version.version} on GitHub
          </a>
        </section>
      )}

      <section className="card space-y-4">
        <h2 className="text-sm font-semibold text-ink-200">Support</h2>
        <p className="text-sm text-ink-400">
          Copy or save a local JSON file with your app version, environment,
          recent logs, profile names, and routing diagnostics.
        </p>
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            className="btn-primary"
            disabled={supportBusy}
            onClick={() => void copySupportBundle()}
          >
            {supportBusy ? "Working…" : "Generate support bundle"}
          </button>
          <button
            type="button"
            className="btn-secondary"
            disabled={supportBusy}
            onClick={() => void downloadSupportBundle()}
          >
            Download JSON
          </button>
        </div>
      </section>
    </div>
  );
}
