import { invoke } from "@tauri-apps/api/core";

export interface ApprovalRequest {
  requestId: string;
  tool: string;
  scope: string;
  device: string;
  argumentDigest: string;
  expiresAt: number;
}

export async function pendingApprovals(): Promise<ApprovalRequest[]> {
  return invoke<ApprovalRequest[]>("device_console_pending_approvals");
}

export async function approveRequest(requestId: string): Promise<string> {
  return invoke<string>("device_console_approve_request", { requestId });
}

export async function denyRequest(requestId: string): Promise<void> {
  return invoke<void>("device_console_deny_request", { requestId });
}

export async function readApprovalEnabled(): Promise<boolean> {
  return invoke<boolean>("device_console_get_approval_enabled");
}

export async function setApprovalEnabled(enabled: boolean): Promise<void> {
  return invoke<void>("device_console_set_approval_enabled", { enabled });
}
