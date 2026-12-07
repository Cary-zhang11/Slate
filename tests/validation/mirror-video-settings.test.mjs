import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const desktop = fileURLToPath(new URL("../../apps/desktop/", import.meta.url));
const esbuild = new URL("../../apps/desktop/node_modules/esbuild/lib/main.js", import.meta.url);
const chromium = [
  process.env.SLATE_TEST_CHROMIUM,
  process.env.ProgramFiles && join(process.env.ProgramFiles, "Google/Chrome/Application/chrome.exe"),
  process.env["ProgramFiles(x86)"] && join(process.env["ProgramFiles(x86)"], "Microsoft/Edge/Application/msedge.exe")
].find(path => path && existsSync(path));

test("right settings save video caps without touching the current stream", {
  skip: !chromium || !existsSync(esbuild) ? "requires Chromium and desktop npm ci" : false
}, async () => {
  const { build } = await import(esbuild.href);
  const dir = mkdtempSync(join(tmpdir(), "slate-video-settings-"));
  try {
    await build({
      absWorkingDir: desktop,
      stdin: {
        loader: "tsx", resolveDir: desktop, contents: `
          import { mockIPC } from "@tauri-apps/api/mocks";
          import { createRoot } from "react-dom/client";
          import { initialState } from "./src/consoleState";
          import { Inspector } from "./src/features/inspector/Inspector";
          const root = createRoot(document.getElementById("root"));
          let profile = { maxSize: 1280, maxFps: 90, bitRate: 16000000 };
          let persisted = false;
          let fail = false;
          const calls = [];
          mockIPC((cmd, args) => {
            calls.push(cmd);
            if (cmd === "device_console_get_video_profile") return { ...profile, persisted };
            if (cmd === "device_console_set_video_profile") {
              if (fail) throw Error("synthetic write refusal");
              profile = args.profile;
              persisted = true;
            }
            if (cmd === "device_console_capabilities" || cmd === "device_console_pending_approvals") return [];
          });
          const render = (tab, platform = "windows") =>
            root.render(<Inspector state={{...initialState, tab, platform}} dispatch={() => {}} />);
          const size = () => document.getElementById("dc-video-max-size");
          const save = () => [...document.querySelectorAll("button")].find(x => x.textContent === "保存画质");
          const check = (b, message) => { if (!b) throw Error(message); };
          async function wait(predicate, message) {
            for (let i = 0; i < 55; i++) {
              if (predicate()) return;
              await new Promise(resolve => setTimeout(resolve, 20));
            }
            throw Error(message);
          }
          const edit = (el, value) => {
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, value);
            el.dispatchEvent(new Event("input", { bubbles: true }));
          };
          async function run() {
            render("settings");
            await wait(() => size()?.value === "1280", "offline settings did not load the configured size");
            check(document.getElementById("dc-video-max-fps").value === "90", "wrong initial fps");
            check(document.getElementById("dc-video-bit-rate").value === "16", "wrong initial Mbps");
            check(!save()?.disabled, "unsaved defaults should be pinnable");
            edit(size(), "1600");
            await wait(() => !save()?.disabled, "edited settings never became savable");
            fail = true;
            save().click();
            await wait(() => document.querySelector('[role="alert"]')?.textContent.includes("保存失败"), "write failure not shown");
            check(profile.maxSize === 1280, "failed write changed the saved settings");
            fail = false;
            save().click();
            await wait(() => document.querySelector('[role="status"]')?.textContent.includes("下次"), "success did not explain when it applies");
            check(profile.maxSize === 1600 && profile.maxFps === 90 && profile.bitRate === 16000000, "wrong saved profile");
            check(!calls.some(cmd => /start_native_scrcpy|stop_native_scrcpy/.test(cmd)), "saving touched the current stream");
            render("info");
            await wait(() => document.getElementById("pane-settings").hidden, "settings tab did not hide");
            root.render(null);
            await wait(() => !size(), "settings did not unmount");
            render("settings");
            await wait(() => size()?.value === "1600", "reopening did not show saved settings");
            check(save()?.disabled, "already saved settings should not prompt another write");
            render("settings", "mac");
            await wait(() => !size(), "unsupported platform should not expose encoder settings");
          }
          run().then(
            () => document.getElementById("result").textContent = "PASS",
            error => document.getElementById("result").textContent = error.message
          );
        `
      },
      bundle: true, jsx: "automatic", outfile: join(dir, "fixture.js"), format: "iife"
    });
    const html = join(dir, "fixture.html");
    writeFileSync(html, '<meta charset="utf-8"><div id="root"></div><output id="result">PENDING</output><script src="fixture.js"></script>');
    const result = spawnSync(chromium, [
      "--headless=new", "--disable-gpu", "--disable-background-networking", "--no-first-run",
      `--user-data-dir=${join(dir, "profile")}`, "--virtual-time-budget=4500", "--dump-dom", pathToFileURL(html).href
    ], { encoding: "utf8", timeout: 45000, maxBuffer: 2 * 1024 * 1024, windowsHide: true });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.match(/<output id="result">([^<]*)/u)?.[1], "PASS");
  } finally {
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
