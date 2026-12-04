import { commands } from "@/bindings";
import type { AppVersionInfo, SupportBundle } from "@/bindings";

import { unwrap } from "./tauri";

export const aboutService = {
  versionInfo: () =>
    unwrap(commands.appVersionInfo()) as Promise<AppVersionInfo>,
  generateSupportBundle: () =>
    unwrap(commands.generateSupportBundle()) as Promise<SupportBundle>,
};
