use device_console_domain::capability::CapabilityState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacHostReadiness {
    pub android_device: CapabilityState,
    pub android_simulator: CapabilityState,
    pub ios_device: CapabilityState,
    pub ios_simulator: CapabilityState,
    pub media: CapabilityState,
    pub input: CapabilityState,
    pub package_install: CapabilityState,
}

impl MacHostReadiness {
    pub fn blind_development() -> Self {
        let unknown = |reason| CapabilityState::unknown(reason).expect("static reason");
        Self {
            android_device: unknown("macOS Android device Gate NOT_RUN"),
            android_simulator: unknown("macOS Android emulator Gate NOT_RUN"),
            ios_device: unknown("iOS physical device Gate NOT_RUN; blind development"),
            ios_simulator: unknown("iOS Simulator Gate NOT_RUN; blind development"),
            media: unknown("macOS native media Gate NOT_RUN"),
            input: unknown("macOS native input Gate NOT_RUN"),
            package_install: unknown("macOS package install Gate NOT_RUN"),
        }
    }

    pub fn all_unknown(&self) -> bool {
        [
            &self.android_device,
            &self.android_simulator,
            &self.ios_device,
            &self.ios_simulator,
            &self.media,
            &self.input,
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
    fn blind_development_does_not_claim_verified_capabilities() {
        let readiness = MacHostReadiness::blind_development();
        assert!(readiness.all_unknown());
        assert!(readiness
            .ios_device
            .reason()
            .unwrap()
            .contains("blind development"));
    }
}
