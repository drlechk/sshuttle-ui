import { createContext, useContext, useRef, useState, type ReactNode } from "react";

import { SudoPasswordDialog } from "@/components/SudoPasswordDialog";
import { connectionService } from "@/services/connection";
import { profilesService } from "@/services/profiles";
import { usesProfileSudo } from "@/services/tauri";
import { sudoService } from "@/services/sudo";

type ConnectProfile = (id: string, action?: "restart") => Promise<boolean>;
const ProfileConnectContext = createContext<ConnectProfile | null>(null);

export function useProfileConnect(): ConnectProfile {
  const connect = useContext(ProfileConnectContext);
  if (!connect) throw new Error("Missing ProfileConnectProvider");
  return connect;
}

export function ProfileConnectProvider({ children }: { children: ReactNode }) {
  const connecting = useRef(false);
  const [prompt, setPrompt] = useState<{
    hasSavedPassword: boolean;
    resolve: (authenticated: boolean) => void;
  } | null>(null);

  const connect: ConnectProfile = async (id, action) => {
    if (connecting.current) return false;
    connecting.current = true;
    try {
      const { config } = await profilesService.get(id);
      if (config.sudo && usesProfileSudo() && !config.vpnEndpointId) {
        const status = await sudoService.status();
        if (status.supported && !status.cached) {
          const authenticated = status.hasSavedPassword &&
            await sudoService.authenticate(null, false).catch(() => false);
          if (!authenticated) {
            const confirmed = await new Promise<boolean>((resolve) =>
              setPrompt({ hasSavedPassword: status.hasSavedPassword, resolve }),
            );
            if (!confirmed) return false;
          }
        }
      }
      if (action === "restart") {
        await connectionService.restart();
      } else {
        await connectionService.startByProfile(id, config.sudo, true);
      }
      return true;
    } finally {
      connecting.current = false;
    }
  };

  const finishPrompt = (authenticated: boolean) => {
    setPrompt(null);
    prompt?.resolve(authenticated);
  };

  return (
    <ProfileConnectContext.Provider value={connect}>
      {children}
      <SudoPasswordDialog
        open={prompt !== null}
        hasSavedPassword={prompt?.hasSavedPassword ?? false}
        onCancel={() => finishPrompt(false)}
        onAuthenticated={() => finishPrompt(true)}
      />
    </ProfileConnectContext.Provider>
  );
}
