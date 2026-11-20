#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceState {
    Device,
    Offline,
    Unauthorized,
    Recovery,
    Sideload,
    NoPermissions,
    Unknown(String),
}

impl DeviceState {
    pub fn is_usable(&self) -> bool {
        matches!(self, Self::Device)
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Device => "device",
            Self::Offline => "offline",
            Self::Unauthorized => "unauthorized",
            Self::Recovery => "recovery",
            Self::Sideload => "sideload",
            Self::NoPermissions => "no permissions",
            Self::Unknown(value) => value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredDevice {
    serial: String,
    state: DeviceState,
}

impl DiscoveredDevice {
    pub fn serial(&self) -> &str {
        &self.serial
    }

    pub fn state(&self) -> &DeviceState {
        &self.state
    }
}

fn parse_state(value: &str) -> DeviceState {
    match value {
        "device" => DeviceState::Device,
        "offline" => DeviceState::Offline,
        "unauthorized" => DeviceState::Unauthorized,
        "recovery" => DeviceState::Recovery,
        "sideload" => DeviceState::Sideload,
        "no" => DeviceState::NoPermissions,
        other => DeviceState::Unknown(other.to_string()),
    }
}

pub fn parse_adb_devices(output: &str) -> Vec<DiscoveredDevice> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !line.starts_with("List of devices"))
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?;
            let state = parts.next()?;
            Some(DiscoveredDevice {
                serial: serial.to_string(),
                state: parse_state(state),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_header_and_blank_lines() {
        let devices = parse_adb_devices("List of devices attached\n\n");
        assert!(devices.is_empty());
    }

    #[test]
    fn parses_states_without_starting_adb() {
        let output = "List of devices attached\nserial-1\tdevice\nserial-2\tunauthorized\nserial-3\toffline\n";
        let devices = parse_adb_devices(output);
        assert_eq!(
            devices
                .iter()
                .map(DiscoveredDevice::state)
                .collect::<Vec<_>>(),
            vec![
                &DeviceState::Device,
                &DeviceState::Unauthorized,
                &DeviceState::Offline
            ]
        );
    }

    #[test]
    fn only_device_state_is_usable() {
        assert!(DeviceState::Device.is_usable());
        assert!(!DeviceState::Offline.is_usable());
        assert!(!DeviceState::Unauthorized.is_usable());
        assert!(!DeviceState::Unknown("custom".to_string()).is_usable());
    }

    #[test]
    fn handles_no_permissions_without_guessing() {
        let devices = parse_adb_devices("serial-1\tno permissions\n");
        assert_eq!(devices[0].state(), &DeviceState::NoPermissions);
        assert_eq!(devices[0].state().label(), "no permissions");
    }
}
