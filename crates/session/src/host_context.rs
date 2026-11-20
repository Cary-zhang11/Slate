use std::collections::HashMap;

use device_console_domain::identity::{HostId, SessionId};

#[derive(Debug, Default)]
pub struct HostContext {
    defaults: HashMap<HostId, SessionId>,
}

impl HostContext {
    pub fn set_default(&mut self, host: HostId, session: SessionId) {
        self.defaults.insert(host, session);
    }

    pub fn resolve(
        &self,
        host: &HostId,
        explicit: Option<SessionId>,
    ) -> Result<SessionId, &'static str> {
        if let Some(session) = explicit {
            return Ok(session);
        }
        self.defaults
            .get(host)
            .cloned()
            .ok_or("host has no default session")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> (HostId, SessionId, HostId, SessionId) {
        (
            HostId::new("host-1").expect("valid host"),
            SessionId::new("session-1").expect("valid session"),
            HostId::new("host-2").expect("valid host"),
            SessionId::new("session-2").expect("valid session"),
        )
    }

    #[test]
    fn defaults_are_isolated_per_host() {
        let (host1, session1, host2, session2) = ids();
        let mut context = HostContext::default();
        context.set_default(host1.clone(), session1.clone());
        context.set_default(host2.clone(), session2.clone());

        assert_eq!(context.resolve(&host1, None), Ok(session1));
        assert_eq!(context.resolve(&host2, None), Ok(session2));
    }

    #[test]
    fn explicit_target_has_priority() {
        let (host1, session1, _, session2) = ids();
        let mut context = HostContext::default();
        context.set_default(host1.clone(), session1);

        assert_eq!(
            context.resolve(&host1, Some(session2.clone())),
            Ok(session2)
        );
    }

    #[test]
    fn no_cross_host_fallback() {
        let (host1, session1, host2, _) = ids();
        let mut context = HostContext::default();
        context.set_default(host1, session1);

        assert!(context.resolve(&host2, None).is_err());
    }
}
