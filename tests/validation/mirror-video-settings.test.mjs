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

test("right settings explain, validate and save video caps without touching the current stream", {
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
          import "./src/styles.css";
          const root = createRoot(document.getElementById("root"));
          let profile = { maxSize: 1280, maxFps: 90, bitRate: 16000000 };
          let persisted = false;
          let emulatorProfile = { maxSize: 960, maxFps: 60, bitRate: 8000000 };
          let emulatorPersisted = false;
          let fail = false;
          let delayedRefresh;
          const appTargets = [];
          const calls = [];
          mockIPC((cmd, args) => {
            calls.push(cmd);
            if (cmd === "device_console_get_video_profile") return args?.scope === "emulator"
              ? { ...emulatorProfile, persisted: emulatorPersisted } : { ...profile, persisted };
            if (cmd === "device_console_set_video_profile") {
              if (fail) throw Error("synthetic write refusal");
              if (args.scope === "emulator") {
                emulatorProfile = args.profile;
                emulatorPersisted = true;
              } else {
                profile = args.profile;
                persisted = true;
              }
            }
            if (cmd === "device_console_list_apps_detailed") {
              appTargets.push(args.serial);
              if (args.serial === "emulator-5556" && appTargets.length === 2) {
                return new Promise(resolve => { delayedRefresh = resolve; });
              }
              return [{ package: args.serial === "emulator-5556" ? "test.emulator" : "test.phone", launchable: true }];
            }
            if (cmd === "device_console_device_info") return {};
            if (cmd === "device_console_capabilities" || cmd === "device_console_pending_approvals") return [];
          });
          const render = (tab, platform = "windows", selectedSerial = null) =>
            root.render(<Inspector state={{...initialState, tab, platform, selectedSerial}} dispatch={() => {}} />);
          const field = name => document.getElementById("dc-video-" + name);
          const size = () => field("max-size");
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
            const hints = [
              ["长边", "1280–1600 px", "256–4096 px"],
              ["帧率上限", "60–90 FPS", "0–240 FPS"],
              ["码率", "12–20 Mbps", "1–100 Mbps"]
            ];
            for (const [label, recommended, allowed] of hints) {
              const trigger = document.querySelector('button[aria-label="' + label + '说明"]');
              check(trigger?.type === "button", "missing non-submit help icon for " + label);
              const tip = document.getElementById(trigger.getAttribute("aria-describedby"));
              check(tip?.getAttribute("role") === "tooltip" && tip.hidden, "help should initially be hidden");
              trigger.dispatchEvent(new PointerEvent("pointerover", { bubbles: true }));
              await wait(() => !tip.hidden, "pointer hover did not open " + label + " help");
              const bounds = tip.getBoundingClientRect();
              const paneElement = trigger.closest(".dc-pane");
              const pane = paneElement.getBoundingClientRect();
              check(bounds.width > 0 && bounds.left >= pane.left && bounds.right <= pane.right, "help overflows the sidebar");
              check(bounds.top >= pane.top && bounds.bottom <= pane.bottom, "help is vertically clipped");
              check(tip.textContent.includes("建议") && tip.textContent.includes(recommended), "missing suggested range for " + label);
              check(tip.textContent.includes("允许") && tip.textContent.includes(allowed), "missing accepted range for " + label);
              if (label === "码率") {
                paneElement.style.maxHeight = (trigger.getBoundingClientRect().bottom - pane.top + 8) + "px";
                window.dispatchEvent(new Event("resize"));
                await wait(() => {
                  const tipRect = tip.getBoundingClientRect();
                  const paneRect = paneElement.getBoundingClientRect();
                  return tipRect.top >= paneRect.top && tipRect.bottom <= paneRect.bottom;
                }, "open help remained clipped after shrinking the sidebar").catch(error => {
                  const geometry = node => [node.getBoundingClientRect().top, node.getBoundingClientRect().bottom];
                  throw Error(error.message + " " + JSON.stringify({
                    tip: geometry(tip), pane: geometry(paneElement), trigger: geometry(trigger), side: tip.dataset.side
                  }));
                });
                paneElement.style.maxHeight = "";
                window.dispatchEvent(new Event("resize"));
              }
              trigger.dispatchEvent(new PointerEvent("pointerout", { bubbles: true, relatedTarget: tip }));
              await new Promise(resolve => setTimeout(resolve, 20));
              check(!tip.hidden, "help should stay open when the pointer moves into it");
              tip.dispatchEvent(new PointerEvent("pointerout", { bubbles: true, relatedTarget: document.body }));
              await wait(() => tip.hidden, "pointer exit did not close " + label + " help");
              trigger.focus();
              await wait(() => !tip.hidden, "keyboard focus did not open " + label + " help");
              trigger.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
              await wait(() => tip.hidden, "Escape did not dismiss " + label + " help");
              trigger.blur();
            }

            const sizeHelp = document.querySelector('button[aria-label="长边说明"]');
            const fpsHelp = document.querySelector('button[aria-label="帧率上限说明"]');
            const visibleTips = () => [...document.querySelectorAll('[role="tooltip"]:not([hidden])')];
            sizeHelp.focus();
            await wait(() => visibleTips().length === 1, "size help did not reopen on focus");
            fpsHelp.dispatchEvent(new PointerEvent("pointerover", { bubbles: true }));
            await wait(() => visibleTips().some(tip => tip.id === fpsHelp.getAttribute("aria-describedby")), "fps help did not open");
            check(visibleTips().length === 1, "a focused icon should not leave two overlapping tooltips");
            fpsHelp.dispatchEvent(new PointerEvent("pointerout", { bubbles: true, relatedTarget: document.body }));
            sizeHelp.blur();

            for (const [name, valid, invalid, limits] of [
              ["max-size", ["0", "256", "4096"], ["", "-1", "1", "255", "256.5", "4097"], "256–4096 px"],
              ["max-fps", ["0", "59.94", "240"], ["", "-0.1", "240.01"], "0–240 FPS"],
              ["bit-rate", ["1", "16.5", "100"], ["", "0.9999999", "100.0000001"], "1–100 Mbps"]
            ]) {
              const input = field(name);
              const original = input.value;
              for (const value of invalid) {
                edit(input, value);
                await wait(() => input.getAttribute("aria-invalid") === "true", name + " did not reject " + value);
                check(save().disabled, "invalid " + name + " did not disable Save");
                const message = document.getElementById(input.getAttribute("aria-describedby"));
                check(message?.textContent.includes(limits), "invalid " + name + " did not show the allowed range");
                input.form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
                check(!calls.includes("device_console_set_video_profile"), "invalid " + name + " reached IPC");
              }
              for (const value of valid) {
                edit(input, value);
                await wait(() => input.value === value && !save().disabled, name + " incorrectly rejected " + value);
                check(!input.hasAttribute("aria-invalid"), "valid " + name + " still marked invalid");
              }
              edit(input, original);
            }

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
            edit(size(), "1680");
            await wait(() => !save()?.disabled, "phone draft was not edited");
            render("settings", "windows", "emulator-5556");
            await wait(() => size()?.value === "960", "emulator did not load its own profile");
            check(document.getElementById("dc-video-profile-title").textContent.includes("模拟器"), "settings scope is unclear");
            check(!calls.includes("device_console_list_apps_detailed"), "hidden apps queried the new device");
            edit(size(), "1024");
            save().click();
            await wait(() => emulatorPersisted, "emulator profile was not saved separately");
            check(profile.maxSize === 1600 && emulatorProfile.maxSize === 1024, "scope switch corrupted a profile");
            render("apps", "windows", "emulator-5556");
            const appsPane = () => document.getElementById("pane-apps");
            await wait(() => appsPane()?.textContent.includes("test.emulator"), "opening apps did not load the device list");
            document.querySelector('button[aria-label="刷新应用列表"]').click();
            await wait(() => Boolean(delayedRefresh), "manual app refresh did not start");
            render("settings", "windows", "physical-device");
            await wait(() => size()?.value === "1680", "device switch discarded the unsaved phone draft");
            delayedRefresh([{ package: "test.stale", launchable: true }]);
            render("apps", "windows", "physical-device");
            await wait(() => appsPane()?.textContent.includes("test.phone"), "stale response blocked reading the new device");
            check(!appsPane().textContent.includes("test.stale"), "late emulator result leaked to the phone");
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
    writeFileSync(html, '<meta charset="utf-8"><link rel="stylesheet" href="fixture.css"><div id="root" class="dc-demo" style="width:260px"></div><output id="result">PENDING</output><script src="fixture.js"></script>');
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
