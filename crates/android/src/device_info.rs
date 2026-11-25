#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    model: Option<String>,
    api_level: Option<String>,
    release: Option<String>,
    abi: Option<String>,
    density: Option<String>,
    physical_size: Option<(u32, u32)>,
}

impl DeviceInfo {
    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    pub fn api_level(&self) -> Option<&str> {
        self.api_level.as_deref()
    }

    pub fn release(&self) -> Option<&str> {
        self.release.as_deref()
    }

    pub fn abi(&self) -> Option<&str> {
        self.abi.as_deref()
    }

    pub fn density(&self) -> Option<&str> {
        self.density.as_deref()
    }

    pub fn physical_size(&self) -> Option<(u32, u32)> {
        self.physical_size
    }
}

fn parse_getprop_line(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim().strip_prefix('[')?;
    let (key, value) = rest.split_once("]: [")?;
    let value = value.strip_suffix(']')?;
    Some((key, value))
}

pub fn from_getprop(output: &str) -> DeviceInfo {
    let mut info = DeviceInfo::default();
    for line in output.lines() {
        let Some((key, value)) = parse_getprop_line(line) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        match key {
            "ro.product.model" => info.model = Some(value.to_string()),
            "ro.build.version.sdk" => info.api_level = Some(value.to_string()),
            "ro.build.version.release" => info.release = Some(value.to_string()),
            "ro.product.cpu.abi" => info.abi = Some(value.to_string()),
            "ro.sf.lcd_density" => info.density = Some(value.to_string()),
            _ => {}
        }
    }
    info
}

pub fn parse_wm_size(output: &str) -> Option<(u32, u32)> {
    output.lines().find_map(|line| {
        let value = line.trim().strip_prefix("Physical size: ")?;
        let (width, height) = value.split_once('x')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    })
}

/// Parse battery level from `dumpsys battery`. Only `level:` is read; a value
/// outside 0..=100 is rejected rather than guessed.
pub fn parse_battery_level(output: &str) -> Option<u8> {
    output.lines().find_map(|line| {
        let value = line.trim().strip_prefix("level: ")?;
        let level: u8 = value.trim().parse().ok()?;
        if level <= 100 { Some(level) } else { None }
    })
}

/// Map `settings get system user_rotation` (0..=3) to a human label. Unknown
/// values are not guessed.
pub fn parse_user_rotation(output: &str) -> Option<&'static str> {
    match output.trim() {
        "0" => Some("0° (竖屏)"),
        "1" => Some("90°"),
        "2" => Some("180°"),
        "3" => Some("270°"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_whitelisted_properties() {
        let output = "[ro.product.model]: [Pixel 9]\n[ro.build.version.sdk]: [36]\n[ro.secret.value]: [hidden]\n";
        let info = from_getprop(output);
        assert_eq!(info.model(), Some("Pixel 9"));
        assert_eq!(info.api_level(), Some("36"));
        assert_eq!(info.release(), None);
    }

    #[test]
    fn empty_values_are_not_guessed() {
        let info = from_getprop("[ro.build.version.release]: []\n");
        assert_eq!(info.release(), None);
    }

    #[test]
    fn parses_physical_size() {
        assert_eq!(
            parse_wm_size("Physical size: 1080x2400\n"),
            Some((1080, 2400))
        );
        assert_eq!(parse_wm_size("Override size: 720x1600\n"), None);
    }

    #[test]
    fn parses_battery_level() {
        let dumpsys = "  level: 85\n  scale: 100\n  status: 2\n";
        assert_eq!(parse_battery_level(dumpsys), Some(85));
        assert_eq!(parse_battery_level("level: 150\n"), None);
    }

    #[test]
    fn parses_user_rotation() {
        assert_eq!(parse_user_rotation("1\n"), Some("90°"));
        assert_eq!(parse_user_rotation("null\n"), None);
    }

    #[test]
    fn malformed_lines_are_ignored() {
        let info = from_getprop("garbage\n[broken\n");
        assert_eq!(info, DeviceInfo::default());
    }
}
