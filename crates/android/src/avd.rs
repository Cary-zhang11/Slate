//! Parsers for official Android SDK / AVD CLI output.
//!
//! All device management goes through the official `emulator` and `avdmanager`
//! CLIs; this module only parses their text output conservatively. No value is
//! guessed: malformed lines are ignored and control characters are stripped.

/// Parse `emulator -list-avds` output into AVD names.
pub fn parse_avd_list(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && line
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        })
        .map(str::to_string)
        .collect()
}

/// Parse a Hyper-V / WSL / virtualization probe into a boolean-ish state.
/// Recognizes explicit "yes"/"no" answers; anything else is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VirtualizationState {
    Available,
    Unavailable,
    Unknown,
}

impl VirtualizationState {
    pub fn label(self) -> &'static str {
        match self {
            VirtualizationState::Available => "可用",
            VirtualizationState::Unavailable => "不可用",
            VirtualizationState::Unknown => "未知",
        }
    }
}

/// Parse the output of a `systeminfo` / feature query for virtualization hints.
/// Only explicit markers are considered; free-form prose is ignored so we do
/// not claim a result we did not observe.
pub fn parse_virtualization(output: &str) -> VirtualizationState {
    let lower = output.to_ascii_lowercase();
    if lower.contains("hyper-v: yes")
        || lower.contains("virtualization: enabled")
        || lower.contains("vmm running")
        || lower.contains("virtualization-based security: status: running")
    {
        VirtualizationState::Available
    } else if lower.contains("hyper-v: no")
        || lower.contains("virtualization: disabled")
        || lower.contains("vmm not running")
        || lower.contains("virtualization-based security: status: not running")
    {
        VirtualizationState::Unavailable
    } else {
        VirtualizationState::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_avd_names() {
        assert_eq!(
            parse_avd_list("Medium_Phone_API_35\nSmall-Phone-API-34\n\n"),
            vec!["Medium_Phone_API_35", "Small-Phone-API-34"]
        );
    }

    #[test]
    fn ignores_malformed_avd_lines() {
        assert_eq!(parse_avd_list("good\nbad name\nhas;semi\n"), vec!["good"]);
    }

    #[test]
    fn parses_virtualization_markers() {
        assert_eq!(
            parse_virtualization("Hyper-V: Yes"),
            VirtualizationState::Available
        );
        assert_eq!(
            parse_virtualization("Virtualization: Disabled"),
            VirtualizationState::Unavailable
        );
        assert_eq!(
            parse_virtualization("Virtualization-based security: Status: Running"),
            VirtualizationState::Available
        );
        assert_eq!(parse_virtualization("random prose"), VirtualizationState::Unknown);
    }
}
