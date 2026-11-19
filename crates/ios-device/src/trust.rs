#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceTrustState {
    Unknown,
    RequiresTrust,
    RequiresDeveloperMode,
    PairingRequired,
    ReadyForProbe,
}

impl DeviceTrustState {
    pub fn is_actionable(&self) -> bool {
        matches!(
            self,
            Self::RequiresTrust | Self::RequiresDeveloperMode | Self::PairingRequired
        )
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Unknown => "未验证",
            Self::RequiresTrust => "需要信任此电脑",
            Self::RequiresDeveloperMode => "需要开启 Developer Mode",
            Self::PairingRequired => "需要配对",
            Self::ReadyForProbe => "可继续探测",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_is_not_actionable() {
        assert!(!DeviceTrustState::Unknown.is_actionable());
    }

    #[test]
    fn blocker_states_are_actionable() {
        assert!(DeviceTrustState::RequiresTrust.is_actionable());
        assert!(DeviceTrustState::RequiresDeveloperMode.is_actionable());
        assert!(DeviceTrustState::PairingRequired.is_actionable());
    }

    #[test]
    fn ready_for_probe_is_terminal_for_trust_check() {
        assert!(!DeviceTrustState::ReadyForProbe.is_actionable());
        assert_eq!(DeviceTrustState::ReadyForProbe.label(), "可继续探测");
    }
}
