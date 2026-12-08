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

test("MCP panel shares status, handles explicit checks and decisions, and opens tools in an isolated dialog", {
  skip: !chromium || !existsSync(esbuild) ? "requires Chromium and desktop npm ci" : false
}, async () => {
  const { build } = await import(esbuild.href);
  const dir = mkdtempSync(join(tmpdir(), "slate-mcp-panel-"));
  try {
    await build({
      absWorkingDir: desktop, bundle: true, jsx: "automatic", outfile: join(dir, "fixture.js"),
      stdin: { loader: "tsx", resolveDir: desktop, contents: `
        import "./src/styles.css";
        import { mockIPC } from "@tauri-apps/api/mocks";
        import { emit } from "@tauri-apps/api/event";
        import { createRoot } from "react-dom/client";
        import { Inspector } from "./src/features/inspector/Inspector";
        import { initialState } from "./src/consoleState";
        const root = createRoot(document.querySelector("main"));
        const calls = [];
        let status = { revision: 0, pendingRevision: 0, pendingCount: 0,
          mcpEnabled: true, approvalEnabled: true, lastAgentRequestAt: null };
        let requests = [];
        let delayCover = true;
        let finishCover;
        const tools = Array.from({ length: 28 }, (_, i) => ({
          name: "fixture_tool_" + i, scope: "device.read", description: "工具说明 " + i
        }));
        mockIPC((cmd, args) => {
          calls.push([cmd, args]);
          switch (cmd) {
            case "device_console_mcp_status": return status;
            case "device_console_mcp_bridge_path": return { path: "local-bridge.exe", exists: true };
            case "device_console_tools": return { version: 7, tools };
            case "device_console_set_video_popup_covered":
              if (args.covered && delayCover) return new Promise(resolve => { finishCover = resolve; });
              return;
            case "device_console_pending_approvals": return requests;
            case "device_console_mcp_self_test": return { ipc: "passed", screenshot: "passed" };
            case "device_console_deny_request": throw new Error("SECRET-NOT-FOR-UI");
          }
        }, { shouldMockEvents: true });
        globalThis.isTauri = true;
        const render = active => root.render(<div className="dc-demo" data-appearance="dark" style={{ zoom: 1.25 }}><Inspector
          state={{ ...initialState, tab: active ? "mcp" : "settings", selectedSerial: "selected-target" }}
          dispatch={() => {}} /></div>);
        const mcpTab = () => document.querySelector("#inspector-tab-mcp");
        const feedback = () => document.querySelector(".dc-inspector-feedback").textContent;
        const text = () => document.querySelector("main").textContent;
        const button = name => [...document.querySelectorAll("button")].find(b => b.textContent === name);
        const check = (pass, message) => { if (!pass) throw Error(message); };
        const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
        async function wait(check, message) {
          for (let i = 0; i < 45; i++) { if (check()) return; await pause(15); }
          throw Error(message);
        }
        async function run() {
          render(false);
          await wait(() => mcpTab() && calls.some(([cmd]) => cmd.endsWith("mcp_status")), "Inspector did not read initial status");
          requests = [{ requestId: "req-1", tool: "slate_open_url", scope: "device.write",
            summary: "打开网页 · 地址已隐藏", expiresAt: 2999999999, matchesSelection: false,
            rawUrl: "SECRET-NOT-FOR-UI", argumentDigest: "SECRET-NOT-FOR-UI" }];
          status = { ...status, revision: 2, pendingRevision: 1, pendingCount: 1 };
          await emit("device-console://mcp-status", status);
          await emit("device-console://mcp-status", { ...status, revision: 1, pendingCount: 0 });
          await wait(() => mcpTab().getAttribute("aria-label") === "MCP · 1 个待审批",
            "hidden MCP tab badge missed the update or accepted older status");
          await pause(3250);
          check(!calls.some(([cmd]) => cmd.endsWith("pending_approvals") || cmd.endsWith("mcp_self_test") || cmd === "device_console_tools"),
            "hidden panel fetched details or ran self-test");
          check(calls.filter(([cmd]) => cmd.endsWith("mcp_status")).length === 1, "hidden badge polled");
          render(true);
          await wait(() => text().includes("打开网页 · 地址已隐藏") && text().includes("local-bridge.exe"), "safe approval or bridge unavailable");
          check(calls.filter(([cmd]) => cmd.endsWith("mcp_status")).length === 1, "visible panel did not share the badge subscription");
          check(text().includes("req-1"), "approval cannot be matched to the Agent's request id");
          check(text().includes("目标：不是当前选中设备"), "approval did not identify a different selected device");
          check(calls.some(([cmd, args]) => cmd.endsWith("pending_approvals") && args.selectedSerial === "selected-target"),
            "approval did not compare the target against the current selection");
          check(text().includes("尚未收到 Agent 工具请求"), "external Agent state not initially empty");
          check(!text().includes("SECRET-NOT-FOR-UI"), "unexpected raw approval data reached UI");
          check(!calls.some(([cmd]) => cmd.endsWith("mcp_self_test")), "self-test ran automatically");
          button("运行只读自检").click();
          await wait(() => text().includes("设备截图通过"), "self-test result missing");
          check(calls.some(([cmd, args]) => cmd.endsWith("mcp_self_test") && args.serial === "selected-target"), "self-test did not use explicit target");
          check(text().includes("尚未收到 Agent 工具请求"), "self-test masqueraded as Agent activity");
          status = { ...status, revision: 3, lastAgentRequestAt: 1730000000 };
          await emit("device-console://mcp-status", status);
          await wait(() => text().includes("最近 Agent 工具请求"), "Agent event did not update panel");
          button("拒绝").click();
          await wait(() => feedback().includes("未能拒绝"), "decision failure was not reported");
          check(!feedback().includes("SECRET-NOT-FOR-UI"), "decision failure echoed raw error");
          check(calls.some(([cmd, args]) => cmd.endsWith("deny_request") && Object.keys(args).join() === "requestId" && args.requestId === "req-1"), "decision sent an unexpected payload");
          status = { ...status, revision: 4, pendingRevision: 2, pendingCount: 0 };
          await emit("device-console://mcp-status", status);
          await wait(() => text().includes("暂无待审批请求") && !button("批准"), "expired card remained actionable");
          check(!mcpTab().querySelector(".dc-tab-badge"), "expired approval left a badge behind");

          await wait(() => text().includes("Manifest v7"), "tool manifest metadata unavailable");
          const opener = button("查看全部");
          check(opener && opener.getAttribute("aria-haspopup") === "dialog", "tool catalog has no dialog entry");
          check(!text().includes("fixture_tool_27"), "tool list rendered inline while closed");
          const popupStates = () => calls.filter(([cmd]) => cmd === "device_console_set_video_popup_covered")
            .map(([, args]) => args.covered).join(",");
          opener.focus();
          opener.click();
          await wait(() => finishCover, "dialog did not request hiding the native popup");
          check(!document.querySelector("dialog:modal"), "dialog opened before native video was hidden");
          delayCover = false;
          finishCover();
          await wait(() => document.querySelector("dialog:modal"), "dialog did not open after the popup was hidden");
          const dialog = document.querySelector("dialog:modal");
          check(dialog && document.getElementById(dialog.getAttribute("aria-labelledby")).textContent === "MCP 工具清单",
            "named tool catalog is not a top-layer modal");
          const toolList = () => dialog.querySelector(".dc-mcp-tools-list");
          await wait(() => toolList()?.textContent.includes("fixture_tool_27") && toolList().textContent.includes("工具说明 27"),
            "tools are missing from the dialog");
          const list = toolList();
          check(list.scrollHeight > list.clientHeight && getComputedStyle(list).overflowY === "auto",
            "long tool list does not scroll within the dialog");
          const bounds = dialog.getBoundingClientRect();
          check(bounds.left >= 0 && bounds.right <= innerWidth && bounds.top >= 0 && bounds.bottom <= innerHeight,
            "dialog exceeds the zoomed viewport");
          check(document.activeElement === button("关闭"), "initial focus did not move to Close");
          let shortcutReachedWorkspace = false;
          window.addEventListener("keydown", () => { shortcutReachedWorkspace = true; }, { once: true });
          document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "F9", bubbles: true }));
          check(!shortcutReachedWorkspace, "dialog passed shortcut keys to the workspace");
          await wait(() => popupStates() === "true", "native video popup was not covered");
          button("关闭").click();
          await wait(() => !dialog.open && popupStates() === "true,false", "Close did not dismiss the dialog and uncover native video");
          check(document.activeElement === opener, "closing did not restore focus to the tool entry");
          opener.click();
          await wait(() => popupStates() === "true,false,true", "tool catalog could not be reopened");
          // Escape uses the same cancel event. A synthetic keydown does not invoke its default action.
          dialog.dispatchEvent(new Event("cancel", { cancelable: true }));
          await wait(() => !dialog.open && popupStates() === "true,false,true,false",
            "cancel did not dismiss the dialog and uncover native video");
          opener.click();
          await wait(() => popupStates() === "true,false,true,false,true", "tool catalog did not open after cancel");
          render(false);
          await wait(() => !document.querySelector("dialog") && popupStates() === "true,false,true,false,true,false",
            "leaving MCP left the tool dialog or native video coverage behind");
          render(true);
          await wait(() => button("查看全部"), "MCP did not return to a closed tool catalog");
          delayCover = true;
          finishCover = undefined;
          button("查看全部").click();
          await wait(() => finishCover, "pending tool catalog did not request native popup coverage");
          render(false);
          await wait(() => !document.querySelector("dialog"), "pending tool catalog stayed mounted");
          check(popupStates().endsWith(",true"), "restore raced ahead of pending popup coverage");
          finishCover();
          await wait(() => popupStates() === "true,false,true,false,true,false,true,false",
            "leaving MCP during startup stranded native video coverage");
        }
        run().then(() => document.querySelector("#result").textContent = "PASS",
          error => document.querySelector("#result").textContent = error.message);
      ` }
    });
    const html = join(dir, "fixture.html");
    writeFileSync(html, '<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="fixture.css"><main></main><output id="result">WAIT</output><script src="fixture.js"></script>');
    const result = spawnSync(chromium, [
      "--headless=new", "--disable-gpu", "--disable-extensions", "--no-first-run", "--window-size=500,500",
      `--user-data-dir=${join(dir, "profile")}`, "--virtual-time-budget=9000", "--dump-dom", pathToFileURL(html).href
    ], { encoding: "utf8", timeout: 45000, maxBuffer: 2 * 1024 * 1024, windowsHide: true });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.match(/<output id="result">([^<]*)/u)?.[1], "PASS");
  } finally {
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
