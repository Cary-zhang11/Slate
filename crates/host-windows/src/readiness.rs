use device_console_domain::capability::CapabilityState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsHostReadiness {
    pub media_embed: CapabilityState,
    pub input: CapabilityState,
    pub ime: CapabilityState,
    pub adb_coexistence: CapabilityState,
    pub package_install: CapabilityState,
}

impl WindowsHostReadiness {
    pub fn not_run() -> Self {
        let unknown = |reason| CapabilityState::unknown(reason).expect("static reason");
        Self {
            media_embed: unknown("Windows native media embed Gate NOT_RUN"),
            input: unknown("Windows device input Gate NOT_RUN"),
            ime: unknown("Windows IME/Chinese input Gate NOT_RUN"),
            adb_coexistence: unknown("ADB coexistence Gate NOT_RUN"),
            package_install: unknown("Windows package install Gate NOT_RUN"),
        }
    }

    pub fn live_preview_verified() -> Self {
        let unknown = |reason| CapabilityState::unknown(reason).expect("static reason");
        Self {
            media_embed: CapabilityState::Ready,
            input: CapabilityState::Ready,
            ime: unknown("Windows IME/Chinese input Gate NOT_RUN"),
            adb_coexistence: unknown("ADB coexistence Gate NOT_RUN"),
            package_install: unknown("Windows package install Gate NOT_RUN"),
        }
    }

    pub fn all_unknown(&self) -> bool {
        [
            &self.media_embed,
            &self.input,
            &self.ime,
            &self.adb_coexistence,
            &self.package_install,
        ]
        .iter()
        .all(|state| matches!(state, CapabilityState::Unknown { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_preview_verifies_video_and_input_only() {
        let readiness = WindowsHostReadiness::live_preview_verified();
        assert_eq!(readiness.media_embed, CapabilityState::Ready);
        assert_eq!(readiness.input, CapabilityState::Ready);
        assert!(readiness.ime.reason().unwrap().contains("NOT_RUN"));
        assert!(!readiness.all_unknown());
    }

    #[test]
    fn default_readiness_is_not_run() {
        let readiness = WindowsHostReadiness::not_run();
        assert!(readiness.all_unknown());
        assert!(readiness.ime.reason().unwrap().contains("NOT_RUN"));
    }
}
