# ScreenSwitch contributor instructions

- After changes, run the relevant checks and build the universal macOS app on the macOS delivery machine with `pnpm pack:mac:universal`.
- The checkout-relative delivery path is `src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app`. If building in a separate worktree, refresh the bundle at that path in the checkout used for testing.
- Reuse prepared universal Deskflow and DDC resources for app-only changes. If they are missing or the engine sources, patches, or dependencies changed, follow the preparation steps in [README.md](README.md).
- Verify that the bundle exists and contains both `arm64` and `x86_64`. Report build failures or stale bundles explicitly. A local build does not imply a GitHub push or release.
- Do not commit user-specific paths, signing credentials, or local build output.
