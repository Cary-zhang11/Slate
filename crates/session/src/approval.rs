//! MCP approval policy: allowlist + ask-with-timeout + scoped lease binding.
//!
//! Migrated conceptually from Device MCP 0.8.2's `AgentHost.ask()` and cove's
//! `approval-policy.js`, expressed as pure state machine for testability. The
//! desktop side mounts one instance and the IPC layer consults it before any
//! mutating tool runs. No execution happens here — only grant decisions.

use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    /// In the always-allowed allowlist; no prompt needed.
    AutoAllowed,
    /// A pending request was approved for this exact argument digest.
    Approved { lease: String, expires_at: u64 },
    /// A request is pending human approval (tool call should wait/poll).
    Pending { request_id: String, expires_at: u64 },
    /// Explicitly denied by the human.
    Denied,
    /// Request timed out without a decision — must be treated as no execution.
    TimedOut,
    /// Tool is not registered / scope unknown.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub request_id: String,
    pub tool: String,
    pub scope: String,
    /// Target device serial the approval was requested for. An approval is
    /// bound to this device: granting control on device A must never authorize
    /// the same tool on device B.
    pub device: String,
    /// Redacted argument digest; the approval is bound to exactly this call.
    pub argument_digest: String,
    pub expires_at: u64,
}

/// Bounded approval state. `now` is injected as seconds so tests are
/// deterministic (timeout behavior is a Gate requirement).
#[derive(Debug)]
pub struct ApprovalPolicy {
    /// Master switch: `true` = risk-based approval (only risky tools prompt,
    /// allowlisted tools auto-run); `false` = approve everything (no prompts).
    /// Defaults to `false` so external MCP calls work out of the box; the GUI
    /// flips it on when the user wants a prompt before risky actions.
    enabled: bool,
    always_allowed: Vec<String>,
    requests: BTreeMap<String, ApprovalRequest>,
    next_request: u64,
    /// Approved lease token -> (device, digest, expiry). Single-use and bound
    /// to the device the human approved.
    grants: BTreeMap<String, Grant>,
    deny: Vec<String>,
}

/// A granted lease: `device` and `digest` must both match to consume it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Grant {
    device: String,
    digest: String,
    expires_at: u64,
}

impl Default for ApprovalPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            always_allowed: Vec::new(),
            requests: BTreeMap::new(),
            next_request: 0,
            grants: BTreeMap::new(),
            deny: Vec::new(),
        }
    }
}

impl ApprovalPolicy {
    pub fn new(always_allowed: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            always_allowed: always_allowed.into_iter().map(Into::into).collect(),
            ..Self::default()
        }
    }

    /// Whether approval prompts are currently enabled.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Flip the master switch. `false` approves every call without a prompt.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Decide whether a tool call may proceed on `device`. An approval is
    /// bound to both the device serial and the argument digest, so a grant for
    /// device A never authorizes the same call against device B.
    pub fn decide(
        &mut self,
        tool: &str,
        scope: &str,
        device: &str,
        digest: &str,
        timeout_secs: u64,
        now: u64,
    ) -> ApprovalDecision {
        // Master switch off = approve everything; the switch is the user's
        // explicit "trust this agent" decision (Device MCP askBeforeRiskyActions).
        if !self.enabled {
            return ApprovalDecision::AutoAllowed;
        }
        if self.always_allowed.iter().any(|t| t == tool) {
            return ApprovalDecision::AutoAllowed;
        }
        if self.deny.iter().any(|d| d == tool) {
            return ApprovalDecision::Denied;
        }
        // Reuse an existing approval only when BOTH the device and the digest
        // match; a lease is single-use.
        self.grants.retain(|_, grant| grant.expires_at > now);
        if let Some((lease, _)) = self
            .grants
            .iter()
            .find(|(_, grant)| grant.device == device && grant.digest == digest)
        {
            let lease = lease.clone();
            self.grants.remove(&lease);
            return ApprovalDecision::Approved {
                lease,
                expires_at: now + 30,
            };
        }
        // Expire and re-create pending requests, keyed by device + digest.
        self.requests.retain(|_, r| r.expires_at > now);
        if let Some(request) = self
            .requests
            .values()
            .find(|r| r.tool == tool && r.device == device && r.argument_digest == digest)
        {
            return ApprovalDecision::Pending {
                request_id: request.request_id.clone(),
                expires_at: request.expires_at,
            };
        }
        // Never recycle an ID while the desktop is running. A stale UI card
        // must not authorize a different request after a queue removal.
        let Some(sequence) = self.next_request.checked_add(1) else {
            return ApprovalDecision::Unsupported;
        };
        self.next_request = sequence;
        let request_id = format!("req-{now:016x}-{sequence:016x}");
        self.requests.insert(
            request_id.clone(),
            ApprovalRequest {
                request_id: request_id.clone(),
                tool: tool.to_string(),
                scope: scope.to_string(),
                device: device.to_string(),
                argument_digest: digest.to_string(),
                expires_at: now + timeout_secs,
            },
        );
        ApprovalDecision::Pending {
            request_id,
            expires_at: now + timeout_secs,
        }
    }

    pub fn pending(&self, now: u64) -> Vec<ApprovalRequest> {
        let mut out: Vec<ApprovalRequest> = self
            .requests
            .values()
            .filter(|r| r.expires_at > now)
            .cloned()
            .collect();
        out.sort_by(|a, b| a.request_id.cmp(&b.request_id));
        out
    }

    /// Human approves a pending request: bind the lease to that request's exact
    /// device and argument digest so neither a different call nor another
    /// device can replay it.
    pub fn approve(&mut self, request_id: &str, now: u64) -> Result<String, &'static str> {
        let request = self
            .requests
            .remove(request_id)
            .ok_or("approval request not found")?;
        if request.expires_at <= now {
            return Err("approval request expired");
        }
        let lease = format!("mcp-{request_id}");
        self.grants.insert(
            lease.clone(),
            Grant {
                device: request.device,
                digest: request.argument_digest,
                expires_at: now + 120,
            },
        );
        Ok(lease)
    }

    pub fn deny(&mut self, request_id: &str) -> Result<(), &'static str> {
        let request = self
            .requests
            .remove(request_id)
            .ok_or("approval request not found")?;
        self.deny.push(request.tool);
        Ok(())
    }

    pub fn expire_denied(&mut self, tool: &str) {
        self.deny.retain(|d| d != tool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_card_cannot_approve_another_request_in_the_same_second() {
        let mut policy = ApprovalPolicy::default();
        policy.set_enabled(true);
        let enqueue = |policy: &mut ApprovalPolicy, digest: &str| {
            match policy.decide("install_app", "device.write", "device-A", digest, 120, 50) {
                ApprovalDecision::Pending { request_id, .. } => request_id,
                other => panic!("expected pending, got {other:?}"),
            }
        };
        let first = enqueue(&mut policy, "first");
        let second = enqueue(&mut policy, "second");
        policy.approve(&first, 50).unwrap();
        let third = enqueue(&mut policy, "third");
        assert_ne!(second, third);
        assert!(policy.approve(&first, 50).is_err());
        policy.approve(&second, 50).unwrap();
        assert_eq!(enqueue(&mut policy, "third"), third);
        assert!(matches!(
            policy.decide("install_app", "device.write", "device-A", "second", 120, 50),
            ApprovalDecision::Approved { .. }
        ));
    }

    #[test]
    fn allowlist_skips_approval() {
        let mut policy = ApprovalPolicy::new(["device.list"]);
        assert_eq!(
            policy.decide("device.list", "device.read", "S1", "d", 120, 0),
            ApprovalDecision::AutoAllowed
        );
    }

    #[test]
    fn disabled_switch_approves_everything() {
        let mut policy = ApprovalPolicy::new(std::iter::empty::<&str>());
        // Approval is off by default: risky tools run without prompting.
        assert_eq!(policy.enabled(), false);
        assert_eq!(
            policy.decide("uninstall_app", "device.write", "S1", "d", 120, 0),
            ApprovalDecision::AutoAllowed
        );
        assert_eq!(policy.pending(0).len(), 0);
        // Enabling the switch restores the risk gate.
        policy.set_enabled(true);
        assert_eq!(policy.enabled(), true);
        assert!(matches!(
            policy.decide("uninstall_app", "device.write", "S1", "d", 120, 1),
            ApprovalDecision::Pending { .. }
        ));
    }

    #[test]
    fn write_call_requires_pending_then_approval() {
        let mut policy = ApprovalPolicy::new(std::iter::empty::<&str>());
        policy.set_enabled(true);
        let first = policy.decide("device.tap", "device.write", "S1", "digest-1", 120, 100);
        let request_id = match &first {
            ApprovalDecision::Pending { request_id, expires_at } => {
                assert_eq!(*expires_at, 220);
                request_id.clone()
            }
            other => panic!("expected pending, got {other:?}"),
        };
        assert_eq!(policy.pending(100).len(), 1);
        let lease = policy.approve(&request_id, 110).expect("approve");
        let decided = policy.decide("device.tap", "device.write", "S1", "digest-1", 120, 111);
        assert_eq!(
            decided,
            ApprovalDecision::Approved { lease, expires_at: 141 }
        );
        // Lease is single-use.
        assert!(matches!(
            policy.decide("device.tap", "device.write", "S1", "digest-1", 120, 112),
            ApprovalDecision::Pending { .. }
        ));
    }

    #[test]
    fn approval_is_digest_bound() {
        let mut policy = ApprovalPolicy::new(std::iter::empty::<&str>());
        policy.set_enabled(true);
        let request_id =
            match policy.decide("device.tap", "device.write", "S1", "digest-A", 120, 0) {
                ApprovalDecision::Pending { request_id, .. } => request_id,
                other => panic!("expected pending, got {other:?}"),
            };
        policy.approve(&request_id, 0).expect("approve");
        // Same tool, different arguments digest must NOT reuse the lease.
        assert!(matches!(
            policy.decide("device.tap", "device.write", "S1", "digest-B", 120, 1),
            ApprovalDecision::Pending { .. }
        ));
    }

    #[test]
    fn approval_is_device_bound() {
        let mut policy = ApprovalPolicy::new(std::iter::empty::<&str>());
        policy.set_enabled(true);
        // Approve a tap on device S1.
        let request_id =
            match policy.decide("device.tap", "device.write", "S1", "digest-A", 120, 0) {
                ApprovalDecision::Pending { request_id, .. } => request_id,
                other => panic!("expected pending, got {other:?}"),
            };
        let lease = policy.approve(&request_id, 0).expect("approve");
        // Same digest/tool on S1 is authorized.
        assert_eq!(
            policy.decide("device.tap", "device.write", "S1", "digest-A", 120, 1),
            ApprovalDecision::Approved { lease, expires_at: 31 }
        );
        // The identical call against device S2 must NOT reuse the S1 approval.
        assert!(matches!(
            policy.decide("device.tap", "device.write", "S2", "digest-A", 120, 1),
            ApprovalDecision::Pending { .. }
        ));
        // And a pending request exists for S2 specifically.
        let pending = policy.pending(1);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].device, "S2");
    }

    #[test]
    fn timeout_creates_fresh_request() {
        let mut policy = ApprovalPolicy::new(std::iter::empty::<&str>());
        policy.set_enabled(true);
        let first = policy.decide("device.tap", "device.write", "S1", "d", 5, 0);
        let id1 = match first { ApprovalDecision::Pending { request_id, .. } => request_id, _ => panic!() };
        assert_eq!(policy.approve(&id1, 6), Err("approval request expired"));
        let second = policy.decide("device.tap", "device.write", "S1", "d", 5, 6);
        match second {
            ApprovalDecision::Pending { request_id, expires_at } => {
                assert_ne!(request_id, id1);
                assert_eq!(expires_at, 11);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn deny_blocks_until_expired_cleared() {
        let mut policy = ApprovalPolicy::new(std::iter::empty::<&str>());
        policy.set_enabled(true);
        let id = match policy.decide("uninstall_app", "device.write", "S1", "d", 120, 0) {
            ApprovalDecision::Pending { request_id, .. } => request_id,
            _ => panic!(),
        };
        policy.deny(&id).expect("deny");
        assert_eq!(
            policy.decide("uninstall_app", "device.write", "S1", "d", 120, 1),
            ApprovalDecision::Denied
        );
        policy.expire_denied("uninstall_app");
        assert!(matches!(
            policy.decide("uninstall_app", "device.write", "S1", "d", 120, 2),
            ApprovalDecision::Pending { .. }
        ));
    }
}
