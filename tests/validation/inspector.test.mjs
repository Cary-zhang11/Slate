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
const scenarios = [];

function inspectorTest(name, scenario) {
  scenarios.push({ name, scenario });
}

test("Inspector browser fixtures", {
  skip: !chromium || !existsSync(esbuild) ? "requires Chromium and desktop npm ci" : false
}, async t => {
    const { build } = await import(esbuild.href);
    const dir = mkdtempSync(join(tmpdir(), "slate-inspector-"));
    try {
      await build({
        absWorkingDir: desktop, bundle: true, jsx: "automatic", outfile: join(dir, "fixture.js"),
        stdin: { loader: "tsx", resolveDir: desktop, contents: `
          import { mockIPC } from "@tauri-apps/api/mocks";
          import { createRoot } from "react-dom/client";
          import { Inspector } from "./src/features/inspector/Inspector";
          import { initialState, consoleReducer } from "./src/consoleState";
          import "./src/styles.css";
          const root = createRoot(document.getElementById("root"));
          let state = { ...initialState };
          let mirrorStatus;
          let selectedDeviceState;
          const dispatch = action => { state = consoleReducer(state, action); render(); };
          const render = (patch = {}, status = mirrorStatus, deviceState = selectedDeviceState) => {
            state = { ...state, ...patch };
            mirrorStatus = status;
            selectedDeviceState = deviceState;
            root.render(<Inspector state={state} dispatch={dispatch} mirrorStatus={status} selectedDeviceState={deviceState} />);
          };
          const requests = [];
          const defaults = {
            device_console_get_renderer_preference: () => "composition",
            device_console_get_video_profile: () => ({ maxSize: 1600, maxFps: 90, bitRate: 16000000, persisted: true }),
            device_console_capabilities: () => [],
            device_console_pending_approvals: () => [],
          };
          let handlers = {};
          mockIPC((cmd, args) => {
            requests.push({ cmd, args });
            return handlers[cmd]?.(args);
          });
          const pause = (ms = 20) => new Promise(resolve => setTimeout(resolve, ms));
          const check = (value, message) => { if (!value) throw Error(message); };
          const wait = async (predicate, message) => {
            for (let i = 0; i < 55; i++) {
              if (predicate()) return;
              await pause();
            }
            throw Error(message);
          };
          const find = (selector, parent = document) => parent.querySelector(selector);
          const pane = name => find("#pane-" + name);
          const tab = name => find("#inspector-tab-" + name);
          const text = node => node?.textContent ?? "";
          const button = (parent, label) => [...(parent?.querySelectorAll("button") ?? [])]
            .find(node => text(node).trim() === label || node.getAttribute("aria-label") === label);
          const edit = (el, value) => {
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, value);
            el.dispatchEvent(new Event("input", { bubbles: true }));
          };
          const scenarios = [${scenarios.map(({ scenario }) => scenario.toString()).join(",")}];
          const run = async () => {
            const results = [];
            for (const scenario of scenarios) {
              root.render(null);
              await wait(() => !find(".dc-inspector"), "previous Inspector did not unmount");
              state = { ...initialState };
              mirrorStatus = undefined;
              selectedDeviceState = undefined;
              handlers = { ...defaults };
              requests.length = 0;
              window.localStorage.clear();
              try { await scenario(); results.push("PASS"); }
              catch (error) { results.push(String(error)); }
            }
            document.getElementById("result").textContent = encodeURIComponent(JSON.stringify(results));
          };
          void run();
        ` }
      });
      const html = join(dir, "fixture.html");
      writeFileSync(html, '<meta charset="utf-8"><link rel="stylesheet" href="fixture.css"><style>.dc-inspector{height:340px}#root{width:260px}</style><div id="root" class="dc-demo"></div><output id="result">PENDING</output><script src="fixture.js"></script>');
      const result = spawnSync(chromium, [
        "--headless=new", "--disable-gpu", "--disable-background-networking", "--no-first-run",
        `--user-data-dir=${join(dir, "profile")}`, "--virtual-time-budget=12000", "--dump-dom", pathToFileURL(html).href
      ], { encoding: "utf8", timeout: 60000, maxBuffer: 2 * 1024 * 1024, windowsHide: true });
      assert.ifError(result.error);
      assert.equal(result.status, 0, result.stderr);
      const output = result.stdout.match(/<output id="result">([^<]*)/u)?.[1];
      assert.ok(output && output !== "PENDING", "browser fixtures did not finish");
      const outcomes = JSON.parse(decodeURIComponent(output));
      for (const [index, { name }] of scenarios.entries()) {
        await t.test(name, () => assert.equal(outcomes[index], "PASS"));
      }
    } finally {
      rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
});

inspectorTest("Inspector exposes five labeled stable tabs and consumes navigation keys", async () => {
  render({ tab: "settings" });
  await wait(() => tab("settings"), "missing Settings");
  const tabs = [...document.querySelectorAll('[role="tab"]')];
  check(tabs.map(node => text(node).trim()).join("/") === "设置/设备/应用/日志/MCP", "missing visible Inspector labels");
  check(tabs.every(node => find("#" + node.getAttribute("aria-controls"))?.getAttribute("aria-labelledby") === node.id),
    "tab and pane IDs do not point to each other");
  check(tabs.filter(node => node.tabIndex === 0).length === 1, "tablist must have one tab stop");
  for (const node of tabs) {
    const label = node.lastElementChild.getBoundingClientRect();
    const bounds = node.getBoundingClientRect();
    check(label.width > 0 && label.left >= bounds.left && label.right <= bounds.right, "tab label overflows a 260 px sidebar");
  }
  let leakedKeys = 0;
  const countLeak = () => leakedKeys++;
  window.addEventListener("keydown", countLeak);
  tab("settings").focus();
  for (const [key, id] of [["ArrowLeft", "mcp"], ["Home", "settings"], ["ArrowRight", "info"], ["End", "mcp"]]) {
    const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
    document.activeElement.dispatchEvent(event);
    await wait(() => !pane(id).hidden, "navigation did not open " + id);
    check(document.activeElement === tab(id), "navigation did not move focus");
    check(tab(id).tabIndex === 0 && tab(id).getAttribute("aria-selected") === "true", "active tab is not the tab stop");
    check(event.defaultPrevented, "navigation key default action leaked");
  }
  window.removeEventListener("keydown", countLeak);
  check(leakedKeys === 0, "Inspector navigation key reached a global listener");
});

inspectorTest("Inspector restores tab scroll for the same device and resets it on device switch", async () => {
  render({ tab: "settings", selectedSerial: "A" });
  await wait(() => find("#dc-video-max-size"), "Settings did not load");
  const settings = pane("settings");
  settings.scrollTop = 120;
  check(settings.scrollTop >= 100, "fixture did not make Settings scrollable");
  settings.dispatchEvent(new Event("scroll"));
  tab("info").click();
  await wait(() => settings.hidden, "Settings did not hide");
  tab("settings").click();
  await wait(() => !settings.hidden, "Settings did not reopen");
  check(settings.scrollTop >= 100, "same device did not retain tab scroll");
  render({ selectedSerial: "B" });
  await wait(() => settings.scrollTop === 0, "scroll leaked across devices");
});

inspectorTest("Settings distinguishes confirmed current stream from next saved values", async () => {
  const status = {
    serial: "A", phase: "ready", frameReady: true, controlReady: null, renderer: "WebCodecs",
    profile: { maxSize: 1280, maxFps: 60, bitRate: 8000000 }, error: null
  };
  render({ selectedSerial: "A", tab: "settings" });
  await wait(() => find("#dc-video-max-size")?.value === "1600", "next profile did not load");
  const content = () => text(pane("settings"));
  check(content().includes("当前投屏") && content().includes("未知"), "missing runtime state was not reported as unknown");
  render({}, status);
  await wait(() => ["WebCodecs", "1280 px", "60 FPS", "8 Mbps"].every(value => content().includes(value)),
    "runtime settings did not use the actual session");
  check(content().includes("下次投屏") && content().includes("1600 px"), "saved profile was not displayed separately");
  edit(find("#dc-video-max-size"), "1920");
  await pause();
  check(content().includes("1600 px") && !content().includes("1920 px"), "unsaved draft was presented as next");
  button(pane("settings"), "保存画质").click();
  await wait(() => content().includes("1920 px"), "successful save did not update the next profile");
  check(content().includes("1280 px"), "saving changed the current stream display");
  check(!requests.some(({ cmd }) => /(?:start|stop).*scrcpy/u.test(cmd)), "saving tried to restart mirroring");
  render({ selectedSerial: "B" });
  await wait(() => !content().includes("1280 px"), "other device's runtime settings leaked");
  check(content().includes("未知"), "other device's status was treated as known");
});

inspectorTest("Device info card binds details and mirror readiness to the selected device", async () => {
  let finishA;
  handlers.device_console_device_info = ({ serial }) => serial === "A"
    ? new Promise(resolve => { finishA = resolve; }) : { model: "Device B", release: "15", batteryLevel: 0 };
  const status = { serial: "B", phase: "retrying", frameReady: false, controlReady: null,
    renderer: null, profile: null, error: "synthetic transport error" };
  render({ selectedSerial: "A", tab: "info" });
  await wait(() => finishA, "A details were not requested");
  render({ selectedSerial: "B" }, status);
  const content = () => text(pane("info"));
  await wait(() => content().includes("Device B"), "B details were not rendered");
  finishA({ model: "Stale A" });
  await pause();
  check(!content().includes("Stale A"), "A details leaked to B");
  check(["0%", "重试", "控制", "未知", status.error].every(value => content().includes(value)),
    "device card did not report partial readiness and issue context");
});

inspectorTest("Device card uses discovery for ADB state rather than assuming it from live video", async () => {
  handlers.device_console_device_info = () => ({ model: "Selected model" });
  const mirror = { serial: "A", phase: "ready", frameReady: true, controlReady: true,
    renderer: "WebCodecs", profile: null, error: null };
  render({ tab: "info", selectedSerial: "A" }, mirror, null);
  await wait(() => text(pane("info")).includes("Selected model"), "device info did not load");
  const adbRow = () => [...pane("info").querySelectorAll(".dc-row")]
    .find(row => row.firstElementChild?.textContent === "ADB 状态");
  check(text(adbRow()).includes("未知"), "ADB state was inferred from mirroring");
  render({}, mirror, "unauthorized");
  await wait(() => text(adbRow()).includes("未授权"), "discovery's unauthorized state was not shown");
});

inspectorTest("Device does not display an accessibility snapshot returned for a different serial", async () => {
  handlers.device_console_device_info = () => ({ model: "Selected model" });
  handlers.device_console_accessibility_snapshot = () => ({
    serial: "B", source: "wrong device", generation: 1, rotation: "0", nodes: []
  });
  render({ tab: "info", selectedSerial: "A" });
  await wait(() => button(pane("info"), "抓取 UI 树"), "snapshot control did not render");
  button(pane("info"), "抓取 UI 树").click();
  await wait(() => text(find(".dc-inspector-feedback")).includes("不匹配"), "mismatched accessibility snapshot was accepted");
  check(!text(pane("info")).includes("wrong device"), "wrong device's UI tree became visible");
});

inspectorTest("Apps filters locally and does not launch or publish stale work after a device switch", async () => {
  let finishResolve;
  handlers.device_console_list_apps_detailed = ({ serial }) => serial === "A"
    ? [{ package: "test.reader", label: "News Reader", launchable: true },
      { package: "test.music", label: "Audio", launchable: true }]
    : [{ package: "test.other", label: "Other Device", launchable: true }];
  handlers.device_console_resolve_app = () => new Promise(resolve => { finishResolve = resolve; });
  render({ selectedSerial: "A", tab: "apps" });
  const content = () => text(pane("apps"));
  await wait(() => content().includes("News Reader"), "apps did not load");
  const query = find("#dc-app-search");
  check(query, "local app search is missing");
  edit(query, " nEwS ");
  await wait(() => !content().includes("test.music"), "name search did not filter locally");
  check(content().includes("test.reader"), "name search lost the match");
  edit(query, "TEST.MUSIC");
  await wait(() => !content().includes("test.reader") && content().includes("Audio"), "package search did not match locally");
  edit(query, "not-present");
  await wait(() => content().includes("没有匹配的应用"), "missing search empty state");
  check(requests.filter(({ cmd }) => cmd === "device_console_list_apps_detailed").length === 1, "typing queried the device");
  edit(query, "news");
  await wait(() => button(pane("apps"), "启动"), "matching app did not return");
  button(pane("apps"), "启动").click();
  await wait(() => finishResolve, "launch did not start resolution");
  render({ selectedSerial: "B" });
  await wait(() => content().includes("Other Device"), "B got A's filter or busy list");
  render({ selectedSerial: "A" });
  await wait(() => content().includes("News Reader"), "A did not reload when reselected");
  finishResolve({ launchable: true, component: "test.reader/.MainActivity" });
  await pause();
  check(!requests.some(({ cmd }) => cmd === "device_console_launch_app"), "stale A→B→A resolution triggered launch");
  render({ selectedSerial: "B" });
  await wait(() => content().includes("Other Device"), "B did not reload when reselected");
  check(!content().includes("test.reader") && !text(document.querySelector('[role="status"]')).includes("test.reader"),
    "A's result leaked to B");
  const refresh = button(pane("apps"), "刷新应用列表");
  refresh.click();
  await wait(() => text(document.querySelector(".dc-inspector-feedback")).includes("应用列表已刷新"),
    "app refresh did not surface panel-local feedback");
  handlers.device_console_list_apps_detailed = () => { throw Error("synthetic refresh failure"); };
  refresh.click();
  await wait(() => content().includes("仍显示上次读取结果"), "refresh failure was not labeled");
  check(content().includes("Other Device"), "failed same-device refresh erased the last list");
});

inspectorTest("Logs bind pending and returned snapshots to the device; query, reveal and copy stay local", async () => {
  let finishA;
  let clipboard = "";
  Object.defineProperty(navigator, "clipboard", { value: { writeText: async value => { clipboard = value; } } });
  handlers.device_console_device_logs = ({ serial }) => serial === "A"
    ? new Promise(resolve => { finishA = resolve; })
    : { serial: "B", source: "logcat -d", crashCount: 1, truncated: false, lines: [
      { text: "BEFORE: app launched", crashSource: null },
      { text: "FATAL Example crash", crashSource: "AndroidRuntime" },
      { text: "AFTER: stackline", crashSource: null }
    ] };
  render({ selectedSerial: "A", tab: "crashes" });
  const logs = () => pane("crashes");
  await wait(() => button(logs(), "读取日志"), "missing log read control");
  button(logs(), "读取日志").click();
  await wait(() => finishA, "A snapshot was not requested");
  render({ selectedSerial: "B" });
  await wait(() => button(logs(), "读取日志")?.disabled === false && text(logs()).includes("logcat · B"), "B inherited A's pending read");
  button(logs(), "读取日志").click();
  await wait(() => text(logs()).includes("FATAL Example crash"), "B log snapshot did not arrive");
  finishA({ serial: "A", source: "logcat -d", crashCount: 0, lines: [{ text: "STALE A" }] });
  await pause();
  check(!text(logs()).includes("STALE A"), "A snapshot was rendered for B");
  const query = find("#dc-log-filter");
  edit(query, "no match");
  await wait(() => text(logs()).includes("没有匹配的日志"), "missing log query empty state");
  check(requests.filter(({ cmd }) => cmd === "device_console_device_logs").every(({ args }) => args.filter === ""),
    "search was sent to ADB");
  const count = requests.length;
  edit(query, " androidRuntime ");
  await wait(() => !text(logs()).includes("BEFORE:") && text(logs()).includes("FATAL Example"), "log query did not filter locally");
  button(logs(), "显示上下文").click();
  await wait(() => text(logs()).includes("BEFORE:") && text(logs()).includes("AFTER:"), "revealing did not show neighboring lines");
  button(logs(), "复制当前日志").click();
  await wait(() => clipboard.includes("FATAL Example"), "copy did not include the current log");
  check(["设备: B", "logcat -d", "BEFORE:", "AFTER:"].every(value => clipboard.includes(value)), "copy omitted context");
  check(requests.length === count, "query, reveal, or copy called the backend");
  await wait(() => text(find(".dc-inspector-feedback")).includes("已复制"), "copy did not give local feedback");
  handlers.device_console_device_logs = () => ({ serial: "A", source: "wrong target", crashCount: 0, lines: [] });
  button(logs(), "重新读取").click();
  await wait(() => text(find(".dc-inspector-feedback")).includes("不匹配"), "mismatched response serial was silently accepted");
  check(!text(logs()).includes("wrong target"), "mismatched snapshot rendered");
});
