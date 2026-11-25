use std::sync::Mutex;

use serde::Serialize;

use device_console_domain::identity::SessionId;
use device_console_session::approval::{ApprovalDecision, ApprovalPolicy, ApprovalRequest};
use device_console_session::command_service::{CommandDefinition, CommandService};
use device_console_session::lease::ControlLease;
use device_console_session::permission::CallerGrant;

const CONTROL_LEASE_SECONDS: u64 = 15 * 60;
const GUI_HOLDER: &str = "gui";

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
    approval: Mutex<ApprovalPolicy>,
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
        Ok(approval.decide(tool, scope, device, digest, 120, now_secs()))
    }

    pub fn pending_approvals(&self) -> Result<Vec<ApprovalRequest>, String> {
        let approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        Ok(approval.pending(now_secs()))
    }

    pub fn approve_request(&self, request_id: &str) -> Result<String, String> {
        let mut approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        approval.approve(request_id, now_secs()).map_err(|e| e.to_string())
    }

    pub fn deny_request(&self, request_id: &str) -> Result<(), String> {
        let mut approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        approval.deny(request_id).map_err(|e| e.to_string())
    }

    pub fn approval_enabled(&self) -> Result<bool, String> {
        let approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        Ok(approval.enabled())
    }

    pub fn set_approval_enabled(&self, enabled: bool) -> Result<(), String> {
        let mut approval = self.approval.lock().map_err(|_| "approval mutex poisoned")?;
        approval.set_enabled(enabled);
        Ok(())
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
            approval: Mutex::new(approval),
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
) -> Result<Vec<ApprovalRequest>, String> {
    state.pending_approvals()
}

#[tauri::command]
pub fn device_console_approve_request(
    state: tauri::State<'_, CommandServiceState>,
    request_id: String,
) -> Result<String, String> {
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