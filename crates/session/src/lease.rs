use device_console_domain::identity::SessionId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlLease {
    session_id: SessionId,
    holder: String,
    expires_at: u64,
}

impl ControlLease {
    pub fn new(
        session_id: SessionId,
        holder: impl Into<String>,
        expires_at: u64,
    ) -> Result<Self, &'static str> {
        let holder = holder.into();
        if holder.trim().is_empty() {
            return Err("lease holder must not be empty");
        }
        Ok(Self {
            session_id,
            holder,
            expires_at,
        })
    }

    pub fn holder(&self) -> &str {
        &self.holder
    }

    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }

    pub fn is_expired(&self, now: u64) -> bool {
        now >= self.expires_at
    }

    pub fn matches(&self, session_id: &SessionId, holder: &str, now: u64) -> bool {
        !self.is_expired(now) && &self.session_id == session_id && self.holder == holder
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lease() -> ControlLease {
        ControlLease::new(
            SessionId::new("session-1").expect("valid session"),
            "gui",
            100,
        )
        .expect("valid lease")
    }

    #[test]
    fn rejects_empty_holder() {
        assert!(ControlLease::new(
            SessionId::new("session-1").expect("valid session"),
            " ",
            100,
        )
        .is_err());
    }

    #[test]
    fn matches_only_before_expiry() {
        let lease = lease();
        let session = SessionId::new("session-1").expect("valid session");
        assert!(lease.matches(&session, "gui", 99));
        assert!(!lease.matches(&session, "gui", 100));
    }

    #[test]
    fn rejects_wrong_session_or_holder() {
        let lease = lease();
        let session = SessionId::new("session-1").expect("valid session");
        let other = SessionId::new("session-2").expect("valid session");
        assert!(!lease.matches(&other, "gui", 1));
        assert!(!lease.matches(&session, "mcp", 1));
    }
}
