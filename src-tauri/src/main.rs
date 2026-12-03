#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// `cargo build --release` alone does not embed the frontend. Fail rather than
// ship a program that tries to connect to the Vite development server.
#[cfg(all(not(debug_assertions), not(test)))]
const _: () = assert!(
    !tauri::is_dev(),
    "Build releases with the Tauri CLI (pnpm pack:win or pnpm pack:mac)."
);

fn main() {
    ddc_switcher::desktop::run();
}
