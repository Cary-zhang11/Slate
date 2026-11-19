use std::collections::BTreeSet;

use device_console_domain::identity::SessionId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerGrant {
    session_id: SessionId,
    token: String,
    scopes: BTreeSet<String>,
}

impl CallerGrant {
    pub fn new(
        session_id: SessionId,
        token: impl Into<String>,
        scopes: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self, &'static str> {
        let token = token.into();
        if token.trim().is_empty() {
            return Err("caller token must not be empty");
        }

        let scopes = scopes
            .into_iter()
            .map(Into::into)
            .filter(|scope| !scope.trim().is_empty())
            .collect::<BTreeSet<_>>();

        Ok(Self {
            session_id,
            token,
            scopes,
        })
    }

    pub fn allows(&self, session_id: &SessionId, scope: &str) -> bool {
        &self.session_id == session_id && self.scopes.contains(scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> SessionId {
        SessionId::new("session-1").expect("valid session")
    }

    #[test]
    fn rejects_empty_token() {
        assert!(CallerGrant::new(session(), " ", ["command.invoke"]).is_err());
    }

    #[test]
    fn allows_only_matching_session_and_scope() {
        let grant = CallerGrant::new(session(), "opaque-token", ["command.invoke"])
            .expect("valid grant");
        let other = SessionId::new("session-2").expect("valid session");

        assert!(grant.allows(&session(), "command.invoke"));
        assert!(!grant.allows(&other, "command.invoke"));
        assert!(!grant.allows(&session(), "device.adb"));
    }

    #[test]
    fn ignores_empty_scopes() {
        let grant = CallerGrant::new(session(), "opaque-token", [" ", "command.invoke"])
            .expect("valid grant");
        assert!(grant.allows(&session(), "command.invoke"));
        assert!(!grant.allows(&session(), " "));
    }
}
