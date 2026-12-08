use std::sync::{Condvar, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{Emitter, Manager};

use device_console_domain::identity::SessionId;
use device_console_session::approval::{ApprovalDecision, ApprovalPolicy, ApprovalRequest};
use device_console_session::command_service::{CommandDefinition, CommandService};
use device_console_session::lease::ControlLease;
use device_console_session::permission::CallerGrant;

const CONTROL_LEASE_SECONDS: u64 = 15 * 60;
const GUI_HOLDER: &str = "gui";
const MCP_STATUS_EVENT: &str = "device-console://mcp-status";

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlStatus {
    has_lease: bool,
    holder: Option<String>,
    expires_at: Option<u64>,
    now: u64,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    revision: u64,
    pending_revision: u64,
    pending_count: usize,
    mcp_enabled: bool,
    approval_enabled: bool,
    last_agent_request_at: Option<u64>,
}

#[derive(Default)]
struct McpApproval {
    policy: ApprovalPolicy,
    status: McpStatus,
    pending_ids: Vec<String>,
    next_expiry: Option<u64>,
}

impl McpApproval {
    fn status(&mut self, now: u64) -> McpStatus {
        let pending = self.policy.pending(now);
        self.next_expiry = pending.iter().map(|request| request.expires_at).min();
        let ids: Vec<_> = pending.into_iter().map(|request| request.request_id).collect();
        if self.pending_ids != ids {
            self.status.pending_count = ids.len();
            self.pending_ids = ids;
            self.status.pending_revision += 1;
            self.status.revision += 1;
        }
        let mcp_enabled = crate::mcp_ipc::mcp_enabled();
        let approval_enabled = self.policy.enabled();
        if self.status.mcp_enabled != mcp_enabled || self.status.approval_enabled != approval_enabled {
            self.status.revision += 1;
            self.status.mcp_enabled = mcp_enabled;
            self.status.approval_enabled = approval_enabled;
        }
        self.status.clone()
    }
}

/// This is the only approval representation serialized to the WebView. The
/// exact binding (including the legacy argument digest) never leaves policy.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalCard {
    request_id: String,
    tool: &'static str,
    scope: &'static str,
    summary: &'static str,
    expires_at: u64,
    matches_selection: Option<bool>,
}

impl ApprovalCard {
    fn new(request: ApprovalRequest, selected_serial: Option<&str>) -> Self {
        let (tool, summary) = match request.tool.as_str() {
            "install_app" => ("slate_install_app", "安装应用 · APK 路径已隐藏"),
            "uninstall_app" => ("slate_uninstall_app", "卸载应用 · 包名已隐藏，可能删除应用数据"),
            "open_url" => ("slate_open_url", "打开网页 · 地址已隐藏"),
            "open_settings" => ("slate_open_settings", "打开设备设置"),
            "set_setting" => ("slate_set_setting", "更改设备设置 · 设置项和值已隐藏"),
            "set_appearance" => ("slate_set_appearance", "更改设备外观 · 参数已隐藏"),
            _ => ("MCP", "请求执行风险操作 · 参数已隐藏"),
        };
        Self {
            request_id: request.request_id,
            tool,
            scope: "device.write",
            summary,
            expires_at: request.expires_at,
            matches_selection: selected_serial.map(|serial| serial == request.device),
        }
    }
}

/// Product-side command service state.
///
/// Stage 02 delivers an automated-testable session library (`device-console-session`);
/// this type mounts it into the Tauri runtime so the GUI (and, later, MCP) can
/// acquire a control lease and invoke commands through the shared authorization
/// path instead of calling `video_surface` commands directly. It is the
/// foundation for Stage 03's "every feature ships with the GUI command service".
pub struct CommandServiceState {
    service: Mutex<CommandService>,
    session: SessionId,
    lease: Mutex<Option<ControlLease>>,
    /// MCP approval policy. Read tools are allowlisted; mutating tools require
    /// a pending human decision bound to the exact argument digest.
    approval: Mutex<McpApproval>,
    mcp_changed: Condvar,
}

impl CommandServiceState {
    fn gui_grant(&self) -> CallerGrant {
        CallerGrant::new(
            self.session.clone(),
            "gui-console",
            ["device.read", "device.write"],
        )
        .expect("static grant")
    }

    /// Authorize a mutating device command through the shared lease and command
    /// registry. Used by Stage 03 commands (app launch/stop, screenshot, etc.)
    /// so every write path shares the same lease + scope policy as MCP.
    pub fn require_write(&self, command: &str) -> Result<(), String> {
        let lease = self.lease.lock().map_err(|_| "lease mutex poisoned")?;
        let lease = lease.as_ref().ok_or_else(|| "control lease required".to_string())?;
        if !lease.matches(&self.session, GUI_HOLDER, now_secs()) {
            return Err("control lease expired or belongs to another session".to_string());
        }
        let service = self.service.lock().map_err(|_| "service mutex poisoned")?;
        if !service.contains(command) {
            return Err(format!("command {command} is not registered"));
        }
        Ok(())
    }

    /// Decide whether an MCP tool call may proceed. Read-only tools in the
    /// allowlist return AutoAllowed; mutating tools create/consume a pending
    /// approval bound to `digest` (timeout = no execution).
    pub fn decide_mcp(
        &self,
        tool: &str,
        scope: &str,
        device: &str,
        digest: &str,
    ) -> Result<ApprovalDecision, String> {
        let mut approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        let decision = approval.policy.decide(tool, scope, device, digest, 120, now_secs());
        if matches!(decision, ApprovalDecision::Pending { .. }) {
            self.mcp_changed.notify_one();
        }
        Ok(decision)
    }

    pub fn pending_approvals(&self, selected_serial: Option<&str>) -> Result<Vec<ApprovalCard>, String> {
        let approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        Ok(approval.policy.pending(now_secs()).into_iter()
            .map(|request| ApprovalCard::new(request, selected_serial)).collect())
    }

    pub fn approve_request(&self, request_id: &str) -> Result<(), String> {
        let mut approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        let result = approval.policy.approve(request_id, now_secs()).map(drop);
        self.mcp_changed.notify_one();
        result.map_err(str::to_string)
    }

    pub fn deny_request(&self, request_id: &str) -> Result<(), String> {
        let mut approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        let result = approval.policy.deny(request_id);
        self.mcp_changed.notify_one();
        result.map_err(str::to_string)
    }

    pub fn approval_enabled(&self) -> Result<bool, String> {
        let approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        Ok(approval.policy.enabled())
    }

    pub fn set_approval_enabled(&self, enabled: bool) -> Result<(), String> {
        let mut approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        approval.policy.set_enabled(enabled);
        self.mcp_changed.notify_one();
        Ok(())
    }

    pub fn notify_mcp_switch_changed(&self) {
        if let Ok(_guard) = self.approval.lock() {
            self.mcp_changed.notify_one();
        }
    }

    pub fn record_agent_request(&self) {
        if let Ok(mut approval) = self.approval.lock() {
            let now = now_secs();
            // Coalesce frequent gestures: the UI only displays seconds.
            if approval.status.last_agent_request_at != Some(now) {
                approval.status.last_agent_request_at = Some(now);
                approval.status.revision += 1;
                self.mcp_changed.notify_one();
            }
        }
    }

    fn mcp_status(&self) -> Result<McpStatus, String> {
        let mut approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        Ok(approval.status(now_secs()))
    }

    fn snapshot(&self) -> ControlStatus {
        let now = now_secs();
        let lease = self.lease.lock().expect("lease mutex");
        match lease.as_ref() {
            Some(lease) if !lease.is_expired(now) => ControlStatus {
                has_lease: true,
                holder: Some(lease.holder().to_string()),
                expires_at: Some(lease.expires_at()),
                now,
            },
            _ => ControlStatus {
                has_lease: false,
                holder: None,
                expires_at: None,
                now,
            },
        }
    }
}

impl Default for CommandServiceState {
    fn default() -> Self {
        let mut service = CommandService::new();
        for definition in [
            CommandDefinition::new("device.list", "device.read", false),
            CommandDefinition::new("device.info", "device.read", false),
            CommandDefinition::new("device.tap", "device.write", true),
            CommandDefinition::new("device.key", "device.write", true),
            CommandDefinition::new("device.text", "device.write", true),
            CommandDefinition::new("device.app.launch", "device.write", true),
            CommandDefinition::new("device.app.stop", "device.write", true),
            CommandDefinition::new("device.app.install", "device.write", true),
            CommandDefinition::new("device.app.uninstall", "device.write", true),
            CommandDefinition::new("device.release", "device.write", true),
        ] {
            service
                .register(definition.expect("static command definition"))
                .expect("unique command");
        }

        let approval = ApprovalPolicy::new([
            // read-only
            "device.list",
            "device.info",
            "device.screenshot",
            "list_apps",
            "get_device_logs",
            "get_capabilities",
            "get_mirror_stats",
            // high-frequency gestures: auto-allowed (Device MCP / cove treat
            // tapping as normal, not risky — prompting on every tap trains the
            // user to click through, which is the failure mode to avoid).
            "device.tap",
            "double_tap",
            "long_press",
            "swipe",
            "drag",
            "pinch",
            "go_back",
            "input_text",
            "set_clipboard",
            "rotate_device",
            "scroll",
            "press_key",
            "hide_keyboard",
            "screen_power",
            // app lifecycle by known package name is a normal action.
            "launch_app",
            "stop_app",
        ]);
        Self {
            service: Mutex::new(service),
            session: SessionId::new("default").expect("static session id"),
            lease: Mutex::new(None),
            approval: Mutex::new(McpApproval { policy: approval, ..Default::default() }),
            mcp_changed: Condvar::new(),
        }
    }
}

#[tauri::command]
pub fn device_console_acquire_control(
    state: tauri::State<'_, CommandServiceState>,
) -> Result<ControlStatus, String> {
    let expires_at = now_secs() + CONTROL_LEASE_SECONDS;
    let lease = ControlLease::new(state.session.clone(), GUI_HOLDER, expires_at)
        .map_err(|error| error.to_string())?;
    *state.lease.lock().map_err(|_| "lease mutex poisoned")? = Some(lease);
    Ok(state.snapshot())
}

#[tauri::command]
pub fn device_console_release_control(
    state: tauri::State<'_, CommandServiceState>,
) -> Result<ControlStatus, String> {
    *state.lease.lock().map_err(|_| "lease mutex poisoned")? = None;
    Ok(state.snapshot())
}

#[tauri::command]
pub fn device_console_control_status(
    state: tauri::State<'_, CommandServiceState>,
) -> ControlStatus {
    state.snapshot()
}

/// Invoke a registered command through the shared authorization path.
///
/// Read commands (`device.list`, `device.info`) require the caller grant's
/// `device.read` scope. Mutating commands (`device.tap`, `device.key`,
/// `device.text`, `device.release`) additionally require a valid control lease
/// and a unique `operation_id`. This mirrors `video_surface`'s control commands
/// without yet rewiring them; Stage 03 migrates the concrete device commands
/// to dispatch through this entry point.
#[tauri::command]
pub fn device_console_invoke_command(
    state: tauri::State<'_, CommandServiceState>,
    command: String,
    operation_id: Option<String>,
) -> Result<(), String> {
    let grant = state.gui_grant();
    let lease = state.lease.lock().map_err(|_| "lease mutex poisoned")?;
    let lease_ref = lease.as_ref();
    let mut service = state.service.lock().map_err(|_| "service mutex poisoned")?;
    service
        .invoke(
            &command,
            &grant,
            &state.session,
            GUI_HOLDER,
            lease_ref,
            operation_id.as_deref(),
            now_secs(),
        )
        .map_err(|error| error.public_reason().to_string())
}

/// GUI approval queue: list pending MCP requests.
#[tauri::command]
pub fn device_console_pending_approvals(
    state: tauri::State<'_, CommandServiceState>,
    selected_serial: Option<String>,
) -> Result<Vec<ApprovalCard>, String> {
    state.pending_approvals(selected_serial.as_deref())
}

#[tauri::command]
pub fn device_console_mcp_status(
    state: tauri::State<'_, CommandServiceState>,
) -> Result<McpStatus, String> {
    state.mcp_status()
}

/// One process-lifetime emitter: sleep until state changes or the next request
/// expires. Neither a hidden webview nor an idle desktop polls the queue.
pub fn start_mcp_status_emitter(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let state = app.state::<CommandServiceState>();
        let mut last_revision = None;
        let Ok(mut approval) = state.approval.lock() else { return };
        loop {
            let now = now_secs();
            let status = approval.status(now);
            if last_revision != Some(status.revision) {
                last_revision = Some(status.revision);
                drop(approval);
                let _ = app.emit(MCP_STATUS_EVENT, status);
                let Ok(next) = state.approval.lock() else { return };
                approval = next;
                continue;
            }
            let next = match approval.next_expiry {
                Some(expiry) => state.mcp_changed
                    .wait_timeout(approval, Duration::from_secs(expiry.saturating_sub(now)))
                    .map(|(approval, _)| approval)
                    .ok(),
                None => state.mcp_changed.wait(approval).ok(),
            };
            let Some(next) = next else { return };
            approval = next;
        }
    });
}

#[tauri::command]
pub fn device_console_approve_request(
    state: tauri::State<'_, CommandServiceState>,
    request_id: String,
) -> Result<(), String> {
    state.approve_request(&request_id)
}

#[tauri::command]
pub fn device_console_deny_request(
    state: tauri::State<'_, CommandServiceState>,
    request_id: String,
) -> Result<(), String> {
    state.deny_request(&request_id)
}

/// Whether MCP approval prompts are enabled (true = risk-based approval).
#[tauri::command]
pub fn device_console_get_approval_enabled(
    state: tauri::State<'_, CommandServiceState>,
) -> Result<bool, String> {
    state.approval_enabled()
}

/// Flip the MCP approval switch. `false` approves every tool call without a
/// prompt (trust mode); `true` restores risk-based prompts.
#[tauri::command]
pub fn device_console_set_approval_enabled(
    state: tauri::State<'_, CommandServiceState>,
    enabled: bool,
) -> Result<(), String> {
    state.set_approval_enabled(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_approval_view_redacts_private_fields_without_changing_exact_binding() {
        let state = CommandServiceState::default();
        state.set_approval_enabled(true).unwrap();
        let ApprovalDecision::Pending { request_id, .. } = state
            .decide_mcp("open_url", "device.write", "private-serial", "private-url-with-token")
            .unwrap()
        else {
            panic!("risky request must remain pending");
        };
        assert_eq!(state.mcp_status().unwrap().pending_count, 1);
        let view = serde_json::to_value(&state.pending_approvals(Some("different-device")).unwrap()).unwrap();
        assert_eq!(view[0]["matchesSelection"], false);
        let card = view[0].as_object().unwrap();
        assert_eq!(card.len(), 6);
        assert_eq!(card["tool"], "slate_open_url");
        assert_eq!(card["summary"], "打开网页 · 地址已隐藏");
        assert!(!view.to_string().contains("private-"));
        state.approve_request(&request_id).unwrap();
        assert_eq!(state.mcp_status().unwrap().pending_count, 0);
        assert!(matches!(
            state.decide_mcp("open_url", "device.write", "private-serial", "private-url-with-token").unwrap(),
            ApprovalDecision::Approved { .. }
        ));
        assert!(matches!(
            state.decide_mcp("open_url", "device.write", "private-serial", "private-url-with-token").unwrap(),
            ApprovalDecision::Pending { .. }
        ));
    }

    #[test]
    fn mcp_status_tracks_queue_membership_and_expires_without_reads_of_approval_details() {
        let mut mcp = McpApproval::default();
        mcp.policy.set_enabled(true);
        assert_eq!(mcp.status(1).pending_count, 0);
        mcp.policy.decide("open_url", "device.write", "private-serial", "secret", 3, 1);
        let pending = mcp.status(1);
        assert_eq!(pending.pending_count, 1);
        let expired = mcp.status(4);
        assert_eq!(expired.pending_count, 0);
        assert!(expired.pending_revision > pending.pending_revision);
        assert!(expired.revision > pending.revision);
    }

    #[test]
    fn default_state_registers_standard_commands() {
        let state = CommandServiceState::default();
        let mut service = state.service.lock().expect("service mutex");
        // Read command succeeds with the GUI grant and no lease.
        assert!(service
            .invoke(
                "device.list",
                &state.gui_grant(),
                &state.session,
                GUI_HOLDER,
                None,
                None,
                now_secs(),
            )
            .is_ok());
    }

    #[test]
    fn mutating_command_requires_lease_and_operation() {
        let state = CommandServiceState::default();
        let mut service = state.service.lock().expect("service mutex");
        let grant = state.gui_grant();

        // No lease -> rejected.
        assert!(service
            .invoke(
                "device.tap",
                &grant,
                &state.session,
                GUI_HOLDER,
                None,
                Some("op-1"),
                now_secs(),
            )
            .is_err());

        // With a lease and operation id -> accepted.
        let lease = ControlLease::new(
            state.session.clone(),
            GUI_HOLDER,
            now_secs() + CONTROL_LEASE_SECONDS,
        )
        .expect("valid lease");
        assert!(service
            .invoke(
                "device.tap",
                &grant,
                &state.session,
                GUI_HOLDER,
                Some(&lease),
                Some("op-1"),
                now_secs(),
            )
            .is_ok());
    }
}
