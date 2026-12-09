import { hasOpenConnect } from "@/edition";
import { Suspense, lazy } from "react";
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";

import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { OpenConnectLogin } from "@/components/OpenConnectLogin";
import { isTauri } from "@/services/tauri";
import { AppShell } from "@/layout/AppShell";
import { NavigateRegistrar } from "@/components/NavigateRegistrar";
import { PageLoading } from "@/components/PageLoading";
import { ProfileConnectProvider } from "@/components/ProfileConnectProvider";

const OpenConnectPage = lazy(() =>
  import("@/pages/OpenConnectPage").then((m) => ({ default: m.OpenConnectPage })),
);
const DashboardPage = lazy(() =>
  import("@/pages/DashboardPage").then((m) => ({ default: m.DashboardPage })),
);
const ProfilesPage = lazy(() =>
  import("@/pages/ProfilesPage").then((m) => ({ default: m.ProfilesPage })),
);
const ProfileEditorPage = lazy(() =>
  import("@/pages/ProfileEditorPage").then((m) => ({
    default: m.ProfileEditorPage,
  })),
);
const LogsPage = lazy(() =>
  import("@/pages/LogsPage").then((m) => ({ default: m.LogsPage })),
);
const DnsPage = lazy(() =>
  import("@/pages/DnsPage").then((m) => ({ default: m.DnsPage })),
);
const NetworkServicesPage = lazy(() => import("@/pages/NetworkServicesPage"));
const DiagnosticsPage = lazy(() =>
  import("@/pages/DiagnosticsPage").then((m) => ({
    default: m.DiagnosticsPage,
  })),
);
const SettingsPage = lazy(() =>
  import("@/pages/SettingsPage").then((m) => ({ default: m.SettingsPage })),
);
const AboutPage = lazy(() =>
  import("@/pages/AboutPage").then((m) => ({ default: m.AboutPage })),
);
const AuditLogPage = lazy(() =>
  import("@/pages/AuditLogPage").then((m) => ({ default: m.AuditLogPage })),
);

export default function App() {
  if (hasOpenConnect && isTauri() && getCurrentWebviewWindow().label.startsWith("vpn-login-")) {
    return <OpenConnectLogin standalone />;
  }
  return (
    <BrowserRouter>
      <NavigateRegistrar />
      <Suspense fallback={<PageLoading />}>
        <Routes>
          <Route element={
            <ProfileConnectProvider>
              <AppShell />
            </ProfileConnectProvider>
          }>
            <Route index element={<DashboardPage />} />
            {hasOpenConnect && <Route path="openconnect" element={<OpenConnectPage />} />}
            <Route path="profiles" element={<ProfilesPage />} />
            <Route path="profiles/new" element={<ProfileEditorPage />} />
            <Route path="profiles/:id/edit" element={<ProfileEditorPage />} />
            <Route path="logs" element={<LogsPage />} />
            <Route path="network-services" element={<NetworkServicesPage />} />
            <Route path="dns" element={<DnsPage />} />
            <Route path="diagnostics" element={<DiagnosticsPage />} />
            <Route path="settings" element={<SettingsPage />} />
            <Route path="about" element={<AboutPage />} />
            <Route path="audit" element={<AuditLogPage />} />
            <Route path="*" element={<Navigate to="/" replace />} />
          </Route>
        </Routes>
      </Suspense>
    </BrowserRouter>
  );
}
