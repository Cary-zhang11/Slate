#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleError {
    InvalidInput(&'static str),
    PermissionDenied(&'static str),
    SessionClosed(&'static str),
    Internal,
}

impl ConsoleError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput(_) => "INVALID_INPUT",
            Self::PermissionDenied(_) => "PERMISSION_DENIED",
            Self::SessionClosed(_) => "SESSION_CLOSED",
            Self::Internal => "INTERNAL",
        }
    }

    pub fn public_reason(&self) -> &'static str {
        match self {
            Self::InvalidInput(reason)
            | Self::PermissionDenied(reason)
            | Self::SessionClosed(reason) => reason,
            Self::Internal => "internal error",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_stable_error_codes() {
        assert_eq!(ConsoleError::InvalidInput("bad id").code(), "INVALID_INPUT");
        assert_eq!(
            ConsoleError::PermissionDenied("no grant").code(),
            "PERMISSION_DENIED"
        );
        assert_eq!(
            ConsoleError::SessionClosed("closed").code(),
            "SESSION_CLOSED"
        );
        assert_eq!(ConsoleError::Internal.code(), "INTERNAL");
    }

    #[test]
    fn internal_error_does_not_leak_details() {
        assert_eq!(ConsoleError::Internal.public_reason(), "internal error");
    }
}
