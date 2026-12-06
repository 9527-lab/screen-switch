// Smoke-test an installed Windows build: verify that the main UI and the
// overlay render from the Tauri bundle (not a dev server).
// Usage: start ScreenSwitch with
//   WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>
// then run: node scripts/test/windows-ui-smoke.mjs <port>
import { setTimeout as sleep } from "node:timers/promises";

const port = Number(process.argv[2]);
if (!Number.isInteger(port) || port < 1 || port > 65535)
  throw new Error("Expected a WebView2 debug port");

async function inspect(target) {
  const url = new URL(target.webSocketDebuggerUrl);
  if (url.hostname !== "127.0.0.1" || Number(url.port) !== port)
    throw new Error("Unexpected debugger address");
  const socket = new WebSocket(url);
  try {
    return await new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error("WebView2 inspection timed out")), 4000);
      socket.addEventListener(
        "open",
        () =>
          socket.send(
            JSON.stringify({
              id: 1,
              method: "Runtime.evaluate",
              params: {
                expression: `({
            url: location.href,
            main: !!document.querySelector('#root .app h1'),
            overlay: !!document.querySelector('#root .overlay-root')
          })`,
                returnByValue: true,
              },
            }),
          ),
        { once: true },
      );
      socket.addEventListener("message", ({ data }) => {
        const reply = JSON.parse(data);
        if (reply.id !== 1) return;
        clearTimeout(timeout);
        if (reply.error || reply.result?.exceptionDetails) reject(new Error(JSON.stringify(reply)));
        else resolve(reply.result.result.value);
      });
      socket.addEventListener(
        "error",
        () => {
          clearTimeout(timeout);
          reject(new Error("Could not connect to the WebView2 debugger"));
        },
        { once: true },
      );
    });
  } finally {
    socket.close();
  }
}

const deadline = Date.now() + 90_000;
let lastResult = "No WebView2 pages appeared";
while (Date.now() < deadline) {
  try {
    const response = await fetch(`http://127.0.0.1:${port}/json/list`, {
      signal: AbortSignal.timeout(4000),
    });
    if (!response.ok) throw new Error(`Debugger returned ${response.status}`);
    const targets = (await response.json()).filter(
      (target) => target.type === "page" && target.webSocketDebuggerUrl,
    );
    const pages = await Promise.all(targets.map(inspect));
    lastResult = JSON.stringify(pages);
    const embedded = pages.filter((page) => new URL(page.url).hostname === "tauri.localhost");
    if (embedded.some((page) => page.main) && embedded.some((page) => page.overlay)) {
      console.log(
        `Verified the main UI and overlay render from the installed Tauri bundle: ${lastResult}`,
      );
      process.exit(0);
    }
  } catch (error) {
    lastResult = String(error);
  }
  await sleep(1000);
}
throw new Error(`Installed UI did not render from the Tauri bundle: ${lastResult}`);
