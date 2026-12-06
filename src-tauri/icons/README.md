# Tunnelportal artwork

The scalable app icon lives in `public/icon.svg`. On macOS, Dock, Finder, and Notification Center use the app bundle’s `ShuttlePortal.icon` catalog for light and dark appearances, with the ICNS as a fallback on older systems. The menu bar uses the same full-color artwork in both appearances. A green check marks a connected tunnel. Windows and Linux use the tray silhouette.

Run `npm run icons` on macOS with Xcode 26 or newer from the project root after editing the artwork. This regenerates the platform bundles, the macOS iconset up to 1024 × 1024, and the 72 × 72 menu bar layers used by the desktop app.
