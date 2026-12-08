import { commands } from "@/bindings";
import type { ConnectionState, SshuttleConfig } from "@/types";
import { unwrap } from "./tauri";

export const connectionService = {
  state: (): Promise<ConnectionState> =>
    commands.connectionState() as Promise<ConnectionState>,
  startByProfile: (profileId: string, sudo?: boolean | null, interactive = false): Promise<ConnectionState> =>
    unwrap(commands.startByProfile({ profileId, sudo, interactive })) as Promise<ConnectionState>,
  startAdHoc: (config: SshuttleConfig, sudo = false): Promise<ConnectionState> =>
    unwrap(commands.startAdHoc({ config, sudo })) as Promise<ConnectionState>,
  stop: async (keepVpn = false): Promise<void> => {
    await unwrap(commands.stop(keepVpn));
  },
  restart: (): Promise<ConnectionState> =>
    unwrap(commands.restart()) as Promise<ConnectionState>,
  preview: (
    config: SshuttleConfig,
  ): Promise<{ command: string; args: string[] }> =>
    unwrap(commands.previewCommand(config)),
};
