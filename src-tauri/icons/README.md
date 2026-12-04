# Tunnelportal artwork

The scalable app icon lives in `public/icon.svg`. The two SVGs in `src-tauri/icons/tray/` share a transparent canvas. The portal is the menu bar silhouette, and the green check marks a connected tunnel. On macOS the portal follows the menu bar appearance.

Run `npm run icons` from the project root after editing the artwork. This regenerates the platform bundles, the macOS iconset up to 1024 × 1024, and the 72 × 72 menu bar layers used by the desktop app.
