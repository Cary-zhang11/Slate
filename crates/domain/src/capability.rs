#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapabilityState {
    Supported,
    Ready,
    Unknown { reason: String },
    Unsupported { reason: String },
    PermissionRequired { reason: String },
    VersionLimited { reason: String },
}

impl CapabilityState {
    pub fn unknown(reason: impl Into<String>) -> Result<Self, &'static str> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err("unknown reason must not be empty");
        }
        Ok(Self::Unknown { reason })
    }

    pub fn unsupported(reason: impl Into<String>) -> Result<Self, &'static str> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err("unsupported reason must not be empty");
        }
        Ok(Self::Unsupported { reason })
    }

    pub fn permission_required(reason: impl Into<String>) -> Result<Self, &'static str> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err("permission reason must not be empty");
        }
        Ok(Self::PermissionRequired { reason })
    }

    pub fn version_limited(reason: impl Into<String>) -> Result<Self, &'static str> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err("version limit reason must not be empty");
        }
        Ok(Self::VersionLimited { reason })
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Unknown { reason }
            | Self::Unsupported { reason }
            | Self::PermissionRequired { reason }
            | Self::VersionLimited { reason } => Some(reason),
            Self::Supported | Self::Ready => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_reasons() {
        assert!(CapabilityState::unsupported(" ").is_err());
        assert!(CapabilityState::permission_required("").is_err());
        assert!(CapabilityState::version_limited("  ").is_err());
        assert!(CapabilityState::unknown("").is_err());
    }

    #[test]
    fn stores_reason_for_limited_states() {
        let state = CapabilityState::permission_required("usb debugging off").expect("valid state");
        assert_eq!(state.reason(), Some("usb debugging off"));
    }
}
