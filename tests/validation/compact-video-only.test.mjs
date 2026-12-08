import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const desktop = fileURLToPath(new URL("../../apps/desktop/", import.meta.url));
const drivers = [
  process.env.SLATE_TEST_CHROMIUM,
  process.env.ProgramFiles && join(process.env.ProgramFiles, "Google/Chrome/Application/chrome.exe"),
  process.env["ProgramFiles(x86)"] && join(process.env["ProgramFiles(x86)"], "Microsoft/Edge/Application/msedge.exe")
];
const chromium = drivers.find(path => path && existsSync(path));
const esbuild = new URL("../../apps/desktop/node_modules/esbuild/lib/main.js", import.meta.url);

test("compact video-only capture reuses the displayed stream and restores normal chrome", {
  skip: !chromium || !existsSync(esbuild) ? "requires Chromium and desktop npm ci" : false
}, async () => {
  const { build } = await import(esbuild.href);
  const dir = mkdtempSync(join(tmpdir(), "slate-capture-test-"));
  try {
    await build({
      absWorkingDir: desktop,
      stdin: {
        loader: "tsx",
        resolveDir: desktop,
        contents: `
          import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
          import { emit } from "@tauri-apps/api/event";
          import { createRoot } from "react-dom/client";
          import "./src/styles.css";
          localStorage.removeItem("slate.native");
          // This fixture supplies a synthetic canvas frame, never decoder or device input.
          globalThis.VideoDecoder ??= class {};
          globalThis.EncodedVideoChunk ??= class {};
          // Drive one discovery tick explicitly. Chromium virtual time treats
          // recurring/background timers differently from a live WebView.
          const nativeSetInterval = window.setInterval.bind(window);
          let tickDiscovery;
          window.setInterval = (callback, delay, ...args) => {
            if (delay === 3000) tickDiscovery = () => callback(...args);
            return nativeSetInterval(callback, delay, ...args);
          };
          mockWindows("main");
          const calls = [];
          let requestId;
          let failResize = false;
          let clampResize = false;
          let maximized = false;
          let finishAvdProbe;
          let avdProbeReleased = false;
          let finishRecording;
          const dpr = devicePixelRatio;
          const size = { width: 800 * dpr, height: 600 * dpr };
          const root = document.getElementById("root");
          // Emulate the viewport receiving Tauri's requested size without
          // creating or resizing any real desktop window.
          const applySize = () => {
            root.style.width = size.width / dpr + "px";
            root.style.height = size.height / dpr + "px";
          };
          applySize();
          mockIPC((cmd, payload) => {
            calls.push([cmd, payload]);
            switch (cmd) {
              case "plugin:window|is_maximized": return maximized;
              case "plugin:window|inner_size": return { ...size };
              case "plugin:window|set_size": {
                if (failResize) { failResize = false; throw Error("synthetic resize error"); }
                const serialized = JSON.parse(JSON.stringify(payload.value));
                if (serialized.Physical) Object.assign(size, serialized.Physical);
                else Object.assign(size, {
                  width: Math.round(serialized.Logical.width * dpr), height: Math.round(serialized.Logical.height * dpr)
                });
                if (clampResize) { clampResize = false; size.width += 30; }
                applySize();
                return;
              }
              case "device_console_list_devices": return [{ serial: "synthetic", usable: true, state: "device" }];
              case "device_console_list_avds": return avdProbeReleased ? []
                : new Promise(resolve => { finishAvdProbe = () => { avdProbeReleased = true; resolve([]); }; });
              case "device_console_capabilities":
              case "device_console_pending_approvals":
              case "device_console_list_apps":
              case "device_console_list_apps_detailed": return [];
              case "device_console_device_info": return { width: 400, height: 800, model: "Synthetic" };
              case "device_console_status": return { phase: "test" };
              case "device_console_start_native_scrcpy":
                requestId = payload.requestId;
                return { serial: "synthetic", scid: "test", width: 400, height: 800, port: 1 };
              case "device_console_native_key": return true;
              case "device_console_capture_screenshot": return { width: 400, height: 800, path: "mock.png", clipboardCopied: false };
              case "device_console_retry_screenshot_copy": return undefined;
              case "device_console_record_screen":
                return new Promise(resolve => { finishRecording = () => resolve({
                  path: "mock.mp4", bytes: 1024, seconds: 10, channel: "test", segments: []
                }); });
              default: return undefined;
            }
          }, { shouldMockEvents: true });
          const read = (label) => document.querySelector('[aria-label="' + label + '"]');
          const visible = (selector) => Boolean(document.querySelector(selector)?.getClientRects().length);
          const press = (key) => window.dispatchEvent(new KeyboardEvent("keydown", { key, cancelable: true }));
          const check = (condition, message) => { if (!condition) throw Error(message); };
          const wait = async (predicate, message) => {
            for (let i = 0; i < 80; i++) {
              if (predicate()) return;
              await new Promise(resolve => setTimeout(resolve, 25));
            }
            throw Error(message);
          };
          const isCapture = () => document.querySelector(".dc-demo")?.dataset.videoOnly === "true";
          const railScreenshot = () => document.querySelector('.dc-compact-rail [aria-label="截图"]');
          const videoOnlyError = () => document.querySelector(".dc-video-only-error")?.textContent ?? "";
          const canvas = () => document.querySelector(".dc-screen canvas");
          const commands = (name) => calls.filter(([cmd]) => cmd === name);
          const run = async () => {
            const { default: App } = await import("./src/App.tsx");
            createRoot(root).render(<App />);
            await wait(() => requestId && !visible(".dc-boot-overlay"), "synthetic stream did not start").catch(error => {
              throw Error(error.message + ": " + document.querySelector("[data-feedback]")?.textContent
                + " (" + calls.map(([cmd]) => cmd).join(", ") + ")");
            });
            await wait(() => document.querySelector("[data-live]")?.textContent === "连接中", "UI claimed live video before the first frame");
            await emit("native-video-opened", { requestId, scid: "test", width: 400, height: 800, codec: "h264" });
            await emit("native-video-stats", {
              requestId, scid: "test", width: 400, height: 800, packets: 1, emitted: 1, queueFull: 0,
              renderFrameIntervalP95Ms: 0, decoderQueueDelayP95Ms: 0, uiPresenterLockWaitP95Ms: 0
            });
            const deviceScans = commands("device_console_list_devices").length;
            const avdScans = commands("device_console_list_avds").length;
            read("切换到精简模式").click();
            await wait(() => read("展开操作栏") && !read("展开操作栏").disabled, "compact mode did not open");
            check(document.querySelector(".dc-compact-device").value === "synthetic", "compact picker lost the discovery snapshot");
            check(commands("device_console_list_devices").length === deviceScans, "changing layouts started a redundant device scan");
            check(typeof tickDiscovery === "function", "no shared discovery poll registered");
            tickDiscovery();
            await wait(() => commands("device_console_list_devices").length === deviceScans + 1,
              "compact discovery stopped instead of continuing the shared poll");
            check(commands("device_console_list_avds").length === avdScans, "hidden AVD list still probes in the background");
            check(finishAvdProbe && !avdProbeReleased, "fixture did not hold the original AVD probe");
            finishAvdProbe();
            check(document.querySelector(".dc-screen-empty strong")?.textContent === "等待投屏画面"
              && getComputedStyle(canvas()).visibility === "hidden", "black canvas hides the waiting status");
            await emit("native-video-first-frame", { requestId, scid: "test" });
            await wait(() => !visible(".dc-screen-empty") && getComputedStyle(canvas()).visibility === "visible",
              "first frame did not reveal the compact canvas");
            check(visible(".dc-systembar") && !visible(".dc-compact-rail") && !isCapture(), "normal compact default changed");
            check(!read("纯画面截图模式") && !document.querySelector('.dc-systembar [aria-label="截图"]'),
              "compact titlebar still has a second capture button");
            check(!visible("[data-mirror-diagnostics]"), "diagnostics should not cover the default view");
            const streamCanvas = canvas();
            const ctx = streamCanvas.getContext("2d");
            ctx.fillStyle = "#ff0000";
            ctx.fillRect(0, 0, streamCanvas.width, streamCanvas.height);
            const normalSize = { ...size };
            const railToggle = read("展开操作栏");
            railToggle.focus();
            press("F10");
            await wait(isCapture, "F10 did not enter capture mode with the rail hidden");
            check(commands("device_console_capture_screenshot").length === 0, "F10 unexpectedly took an original screenshot");
            for (const selector of [".dc-systembar", ".dc-compact-rail", ".dc-feedback", ".dc-screen [data-mirror-diagnostics]"]) {
              check(!visible(selector), "capture still shows " + selector);
            }
            const box = streamCanvas.getBoundingClientRect();
            const viewport = root.getBoundingClientRect();
            check(box.left >= -1 && box.left <= 1 && box.top >= -1 && box.top <= 1, "video did not begin at window origin");
            check(Math.abs(box.right - viewport.right) <= 1 && Math.abs(box.bottom - viewport.bottom) <= 1, "capture viewport has gaps");
            check(Math.abs(size.width - size.height / 2) <= 1, "capture size does not fit the stream aspect");
            check(canvas() === streamCanvas && ctx.getImageData(0, 0, 1, 1).data[0] === 255, "original canvas/frame was replaced");
            press("Escape");
            await wait(() => !isCapture() && document.activeElement === railToggle, "Escape did not restore title/focus");
            check(size.width === normalSize.width && size.height === normalSize.height, "normal window size was not restored");
            check(visible(".dc-systembar") && !visible(".dc-compact-rail"), "hidden rail state was lost");
            read("展开操作栏").click();
            await wait(() => visible(".dc-compact-rail"), "rail could not be opened");
            check(railScreenshot(), "the original screenshot button was removed from the rail");
            const stage = document.querySelector(".dc-screen");
            const originalSize = { ...size };
            railScreenshot().click();
            await wait(() => commands("device_console_capture_screenshot").length === 1, "rail screenshot did not directly capture the phone");
            check(commands("device_console_capture_screenshot")[0][1].serial === "synthetic", "rail screenshot did not target the displayed device");
            await wait(() => read("重试复制截图"), "partial screenshot success did not offer a clipboard-only retry");
            read("重试复制截图").click();
            await wait(() => commands("device_console_retry_screenshot_copy").length === 1, "retry did not copy the already saved file");
            check(commands("device_console_capture_screenshot").length === 1, "clipboard retry captured the device again");
            await wait(() => !railScreenshot().disabled, "screenshot did not leave its busy state");
            stage.dispatchEvent(new KeyboardEvent("keydown", {
              key: "S", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true
            }));
            await wait(() => commands("device_console_capture_screenshot").length === 2, "original capture shortcut did not run");
            check(commands("device_console_capture_screenshot")[1][1].serial === "synthetic", "shortcut did not target the displayed device");
            check(!isCapture() && size.width === originalSize.width && size.height === originalSize.height,
              "original capture unexpectedly resized the window");
            await wait(() => !railScreenshot().disabled, "shortcut capture did not leave its busy state");
            railScreenshot().focus();
            check(document.activeElement === railScreenshot(), "screenshot did not receive focus before F10");
            press("F10");
            await wait(isCapture, "keyboard shortcut did not enter capture mode");
            check(!visible(".dc-compact-rail"), "previously open rail leaked into capture");
            const exit = read("退出纯画面截图模式");
            exit.focus();
            check(document.activeElement === exit, "capture exit is not keyboard focusable");
            exit.click();
            await wait(() => !isCapture() && visible(".dc-compact-rail") && document.activeElement === railScreenshot(),
              "exit button did not restore rail and focus");
            const record = read("录制10秒");
            record.click();
            record.click();
            await wait(() => finishRecording && read("正在处理录制…")?.disabled, "recording did not expose a busy state");
            check(commands("device_console_record_screen").length === 1, "repeated click started two recordings");
            check(commands("device_console_record_screen")[0][1].serial === "synthetic", "recording used the wrong device");
            check(commands("device_console_recording_support").length === 0, "recording invoked an extra capability probe");
            railScreenshot().click();
            await wait(() => commands("device_console_capture_screenshot").length === 3 && !railScreenshot().disabled,
              "screenshot could not complete while the recording was pending");
            finishRecording();
            await wait(() => !read("录制10秒")?.disabled && read("打开录制文件"), "recording did not expose its saved file");
            check(read("重试复制截图"), "recording result replaced the independent screenshot result");
            read("更多设备操作").click();
            await wait(() => read("打开投屏诊断"), "diagnostics was missing from More");
            read("打开投屏诊断").click();
            await wait(() => visible("[data-mirror-diagnostics]"), "opt-in diagnostics did not appear");
            check(!stage.contains(document.querySelector("[data-mirror-diagnostics]")), "native video could mask diagnostics");
            read("关闭投屏诊断").click();
            await wait(() => !visible("[data-mirror-diagnostics]"), "diagnostics did not close");
            const textButton = read("输入文字");
            textButton.click();
            await wait(() => read("注入到真机的文本") && document.activeElement === read("注入到真机的文本"),
              "text control did not focus the editor");
            const textEntry = read("注入到真机的文本");
            check(!stage.contains(textEntry), "native video could cover the text input");
            document.execCommand("insertText", false, "test");
            press("F10");
            await wait(() => isCapture() && !visible(".dc-text-entry"), "text editor leaked into the pure picture");
            press("Escape");
            await wait(() => !isCapture() && document.activeElement === textEntry && textEntry.value === "test",
              "F10 did not restore the text editor draft and focus");
            textEntry.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true }));
            check(commands("device_console_native_text").length === 0, "IME confirmation was sent as device input");
            textEntry.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
            await wait(() => !read("注入到真机的文本") && document.activeElement === textButton, "closing text did not restore focus");
            read("收起操作栏").click();
            await wait(() => !visible(".dc-compact-rail"), "rail could not collapse");
            stage.dispatchEvent(new KeyboardEvent("keydown", {
              key: "S", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true
            }));
            await wait(() => commands("device_console_capture_screenshot").length === 4
              && visible(".dc-compact-media-notice") && read("重试复制截图"),
              "shortcut capture did not show a result or retry with the rail collapsed");
            check(!stage.contains(document.querySelector(".dc-compact-media-notice")), "native video could hide the media notice");
            const beforeClampedResize = { ...size };
            clampResize = true;
            press("F10");
            await wait(() => videoOnlyError().includes("无法"), "accepted but clamped resize was not rejected");
            check(!isCapture() && visible(".dc-systembar"), "clamped resize hid the controls");
            check(size.width === beforeClampedResize.width && size.height === beforeClampedResize.height, "clamped resize did not roll back geometry");
            maximized = true;
            press("F10");
            await wait(() => videoOnlyError().includes("最大化"), "maximized window did not provide a recovery indication");
            check(visible(".dc-systembar") && !isCapture(), "maximized window should remain normal");
            maximized = false;
            failResize = true;
            press("F10");
            await wait(() => videoOnlyError().includes("无法调整"), "failed resize did not provide a recovery indication");
            check(!isCapture() && visible(".dc-systembar"), "failed resize left the user without controls");
            press("F10");
            await wait(isCapture, "retry after failed resize did not enter capture");
            check(!visible(".dc-video-only-error"), "an old error would obscure the capture");
            check(commands("device_console_start_native_scrcpy").length === 1, "capture restarted the stream");
            check(commands("device_console_stop_native_scrcpy").length === 0, "capture stopped the stream");
            check(commands("device_console_create_video_surface").length === 0, "default Web capture opened a popup");
            check(commands("device_console_native_key").length === 0, "capture shortcut was sent to the device");
            await emit("native-video-error", { requestId, message: "synthetic disconnect" });
            await wait(() => !isCapture() && visible(".dc-systembar"), "disconnect did not restore chrome");
          };
          run().then(
            () => { document.getElementById("result").textContent = "SLATE_CAPTURE_PASS"; },
            error => { document.getElementById("result").textContent = "SLATE_CAPTURE_FAIL: " + error.message; }
          );
        `
      },
      bundle: true,
      jsx: "automatic",
      outfile: join(dir, "fixture.js"),
      format: "iife"
    });
    const html = join(dir, "fixture.html");
    writeFileSync(html, '<link rel="stylesheet" href="fixture.css"><div id="root"></div><output hidden id="result">PENDING</output><script src="fixture.js"></script>');
    const result = spawnSync(chromium, [
      "--headless=new", "--disable-gpu", "--disable-background-networking", "--no-first-run", "--no-default-browser-check",
      `--user-data-dir=${join(dir, "profile")}`, "--force-device-scale-factor=1.5", "--window-size=800,600",
      "--virtual-time-budget=9000", "--dump-dom", pathToFileURL(html).href
    ], { encoding: "utf8", timeout: 45000, maxBuffer: 2 * 1024 * 1024, windowsHide: true });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    const outcome = result.stdout.match(/<output hidden="" id="result">([^<]*)/u)?.[1];
    assert.equal(outcome, "SLATE_CAPTURE_PASS");
  } finally {
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
