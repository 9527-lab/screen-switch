# ScreenSwitch local delivery

- After every change to this project, build the universal macOS app in the user's local checkout with `pnpm pack:mac:universal`, after running the relevant checks. A frontend build, dev server, or Rust test is not a substitute for the app bundle.
- The user tests `/Users/hehaoyang/AgentWorkspace/ScreenSwitch/src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app`. Refresh that exact path. If building in a worktree, make sure the verified bundle is delivered to that path, not only to the worktree's build output.
- Reuse existing prepared universal Deskflow and DDC resources for app-only changes. If they are missing or need updating, follow the macOS preparation steps in `README.md` before packaging.
- Before handing off, verify the bundle exists and its executable contains both `arm64` and `x86_64`. Report any build failure or stale bundle explicitly. A local build does not imply a GitHub push or release.
