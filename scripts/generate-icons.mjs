import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const icons = join(root, "src-tauri", "icons");
const scratch = mkdtempSync(join(tmpdir(), "sshuttle-icons-"));
const render = (source, ...args) =>
  execFileSync(process.execPath, ["node_modules/@tauri-apps/cli/tauri.js", "icon", source, ...args], {
    cwd: root,
    stdio: "inherit",
  });

try {
  render("public/icon.svg", "--output", icons, "--ios-color", "#ff9566");
  renameSync(join(icons, "icon.icns"), join(icons, "ShuttlePortal.icns"));
  const sizes = [16, 32, 64, 72, 128, 256, 512, 1024];
  render("public/icon.svg", "--output", scratch, ...sizes.flatMap((size) => ["--png", String(size)]));
  for (const size of [16, 32, 128, 256, 512, 1024]) {
    for (const scale of size === 1024 ? [1] : [1, 2]) {
      const suffix = scale === 2 ? "@2x" : "";
      copyFileSync(join(scratch, `${size * scale}x${size * scale}.png`),
        join(icons, "AppIcon.iconset", `icon_${size}x${size}${suffix}.png`));
    }
  }
  copyFileSync(join(scratch, "72x72.png"), join(icons, "tray", "portal-color.png"));
  // Icon Composer applies the system corner mask. Let the badge bleed to
  // its edges so the catalog background cannot show through a second mask.
  const artwork = readFileSync(join(root, "public/icon.svg"), "utf8");
  writeFileSync(join(icons, "ShuttlePortal.icon", "Assets", "portal.svg"),
    artwork.replace('<g clip-path="url(#tile)">', "<g>"));
  if (process.platform === "darwin") {
    execFileSync("xcrun", [
      "actool", join(icons, "ShuttlePortal.icon"), "--compile", scratch,
      "--platform", "macosx", "--minimum-deployment-target", "10.15",
      "--app-icon", "ShuttlePortal", "--output-partial-info-plist", join(scratch, "info.plist"),
    ], { stdio: "inherit" });
    copyFileSync(join(scratch, "Assets.car"), join(icons, "Assets.car"));
  }
  for (const name of ["portal", "badge"]) {
    render(join(icons, "tray", name + ".svg"), "--output", scratch, "--png", "72");
    copyFileSync(join(scratch, "72x72.png"), join(icons, "tray", name + ".png"));
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
