import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

export const MCP_STATUS_EVENT = "device-console://mcp-status";

export interface McpStatus {
  revision: number;
  pendingRevision: number;
  pendingCount: number;
  mcpEnabled: boolean;
  approvalEnabled: boolean;
  lastAgentRequestAt: number | null;
}

/** One initial snapshot plus events; safe to mount for a tab's background badge. */
export function useMcpStatus(enabled = true): McpStatus | null {
  const [status, setStatus] = useState<McpStatus | null>(null);
  useEffect(() => {
    if (!enabled) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    const accept = (next: McpStatus) => {
      if (!active) return;
      setStatus(previous => previous && previous.revision >= next.revision ? previous : next);
    };
    void (async () => {
      // Subscribe before reading so a change during mount is not missed.
      try {
        const cleanup = await listen<McpStatus>(MCP_STATUS_EVENT, event => accept(event.payload));
        if (!active) { cleanup(); return; }
        unlisten = cleanup;
      } catch { /* Still read the initial status if listening is unavailable. */ }
      if (!active) return;
      try {
        const initial = await invoke<McpStatus>("device_console_mcp_status");
        if (initial) accept(initial);
      } catch { /* No local backend (for example, in the web preview). */ }
    })();
    return () => {
      active = false;
      unlisten?.();
    };
  }, [enabled]);
  return status;
}

export interface ApprovalCard {
  requestId: string;
  tool: string;
  scope: string;
  summary: string;
  expiresAt: number;
  matchesSelection: boolean | null;
}

export async function pendingApprovals(selectedSerial: string | null): Promise<ApprovalCard[]> {
  return invoke<ApprovalCard[]>("device_console_pending_approvals", { selectedSerial });
}

export async function approveRequest(requestId: string): Promise<void> {
  return invoke<void>("device_console_approve_request", { requestId });
}

export async function denyRequest(requestId: string): Promise<void> {
  return invoke<void>("device_console_deny_request", { requestId });
}

export async function setApprovalEnabled(enabled: boolean): Promise<void> {
  return invoke<void>("device_console_set_approval_enabled", { enabled });
}

export interface McpSelfTest {
  ipc: "passed" | "disabled" | "failed";
  screenshot: "passed" | "failed" | "noTarget" | "skipped";
}

export async function runMcpSelfTest(serial: string | null): Promise<McpSelfTest> {
  return invoke<McpSelfTest>("device_console_mcp_self_test", { serial });
}
