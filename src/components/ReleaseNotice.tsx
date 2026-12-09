import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { open } from "@tauri-apps/plugin-shell";
import { compareVersions, validateStrict } from "compare-versions";

import { isTauri } from "@/services/tauri";
import { toastError } from "@/utils/toastError";

const repo = "drlechk/sshuttle-ui";
const hour = 60 * 60 * 1000;

interface Release {
  tag_name: string;
  draft: boolean;
  prerelease: boolean;
}

export function ReleaseNotice() {
  const [tag, setTag] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri()) return;
    let pending: AbortController | null = null;
    let disposed = false;

    async function check() {
      if (pending) return;
      pending = new AbortController();
      const timeout = window.setTimeout(() => pending?.abort(), 10_000);
      try {
        const response = await fetch(`https://api.github.com/repos/${repo}/releases/latest`, {
          signal: pending.signal,
          credentials: "omit",
          referrerPolicy: "no-referrer",
        });
        if (!response.ok) return;
        const release: Release = await response.json();
        if (typeof release.tag_name !== "string" || release.draft !== false || release.prerelease !== false) return;
        const version = release.tag_name.replace(/^v/, "");
        if (!validateStrict(version)) return;
        const installed = await getVersion();
        if (!disposed) setTag(compareVersions(version, installed) > 0 ? release.tag_name : null);
      } catch {
        // Keep any previously found release visible while offline or rate limited.
      } finally {
        window.clearTimeout(timeout);
        pending = null;
      }
    }

    void check();
    const timer = window.setInterval(check, hour);
    window.addEventListener("online", check);
    return () => {
      disposed = true;
      pending?.abort();
      window.clearInterval(timer);
      window.removeEventListener("online", check);
    };
  }, []);

  if (!tag) return null;
  const url = `https://github.com/${repo}/releases/tag/${encodeURIComponent(tag)}`;
  return (
    <aside role="status" className="card mb-4 flex flex-wrap items-center justify-between gap-3 text-sm">
      <span>Version <strong>{tag}</strong> is available.</span>
      <a
        className="text-brand-400 underline"
        href={url}
        onClick={(event) => {
          event.preventDefault();
          void open(url).catch(toastError);
        }}
      >
        View release on GitHub
      </a>
    </aside>
  );
}
