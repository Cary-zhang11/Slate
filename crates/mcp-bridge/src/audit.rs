use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEvent {
    tool: String,
    session: String,
    caller: String,
    outcome: String,
    detail: String,
}

impl AuditEvent {
    pub fn new(
        tool: impl Into<String>,
        session: impl Into<String>,
        caller: impl Into<String>,
        outcome: impl Into<String>,
        detail: impl Into<String>,
    ) -> Result<Self, &'static str> {
        let tool = tool.into();
        let session = session.into();
        let caller = caller.into();
        let outcome = outcome.into();
        if tool.trim().is_empty()
            || session.trim().is_empty()
            || caller.trim().is_empty()
            || outcome.trim().is_empty()
        {
            return Err("audit identity and outcome must not be empty");
        }
        Ok(Self {
            tool,
            session,
            caller,
            outcome,
            detail: redact(&detail.into()),
        })
    }

    pub fn tool(&self) -> &str {
        &self.tool
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }
}

pub fn redact(detail: &str) -> String {
    detail
        .split_whitespace()
        .map(|token| {
            let lowered = token.to_ascii_lowercase();
            if lowered.starts_with("sk-") {
                return "[REDACTED]".to_string();
            }
            if let Some(position) = token.find(|char| char == '=' || char == ':') {
                let key = lowered.get(..position).unwrap_or("");
                if key.contains("password")
                    || key.contains("token")
                    || key.contains("secret")
                    || key.contains("key")
                {
                    return format!("{}=[REDACTED]", &token[..position]);
                }
            }
            token.to_string()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug)]
pub struct AuditLog {
    events: VecDeque<AuditEvent>,
    capacity: usize,
}

impl AuditLog {
    pub fn new(capacity: usize) -> Result<Self, &'static str> {
        if capacity == 0 {
            return Err("audit log capacity must be positive");
        }
        Ok(Self {
            events: VecDeque::with_capacity(capacity),
            capacity,
        })
    }

    pub fn record(&mut self, event: AuditEvent) {
        if self.events.len() == self.capacity {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    pub fn latest(&self) -> Vec<&AuditEvent> {
        self.events.iter().rev().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_secret_tokens_and_key_values() {
        let value = redact("token=abc123 password: secret-value sk-abcdefghijklmnop normal");
        assert!(!value.contains("abc123"));
        assert!(!value.contains("secret-value"));
        assert!(!value.contains("sk-abcdefghijklmnop"));
        assert!(value.contains("normal"));
    }

    #[test]
    fn rejects_empty_audit_identity() {
        assert!(AuditEvent::new("tool", "session", "", "ok", "").is_err());
    }

    #[test]
    fn audit_log_is_bounded() {
        let mut log = AuditLog::new(2).expect("valid log");
        for index in 0..3 {
            log.record(
                AuditEvent::new("tool", "session", "gui", "ok", format!("step-{index}"))
                    .expect("valid event"),
            );
        }
        let latest = log.latest();
        assert_eq!(latest.len(), 2);
        assert_eq!(latest[0].tool(), "tool");
    }
}
