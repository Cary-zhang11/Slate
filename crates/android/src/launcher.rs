/// Extract the launchable component from `cmd package resolve-activity --brief`
/// output. The command prints one or more metadata lines such as
/// `priority=0 preferredOrder=0 ...` followed by a `package/.Activity` line.
/// Only the component line is used; metadata and errors never become a target.
pub fn parse_resolve_activity(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let line = line.trim();
        if line.is_empty() || line.contains('=') || !line.contains('/') {
            return None;
        }
        let (package, activity) = line.split_once('/')?;
        if !is_valid_package_name(package) || !is_valid_activity_name(activity) {
            return None;
        }
        Some(line.to_string())
    })
}

fn is_valid_package_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_')
        && name.split('.').all(|segment| !segment.is_empty())
}

fn is_valid_activity_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_metadata_and_returns_component() {
        let output = "priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=false\ncom.tencent.wework/.launch.LaunchSplashActivity\n";
        assert_eq!(
            parse_resolve_activity(output),
            Some("com.tencent.wework/.launch.LaunchSplashActivity".to_string())
        );
    }

    #[test]
    fn rejects_output_without_component() {
        assert_eq!(parse_resolve_activity("priority=0 isDefault=false\n"), None);
        assert_eq!(parse_resolve_activity(""), None);
    }

    #[test]
    fn rejects_malformed_component() {
        assert_eq!(parse_resolve_activity("bad..name/.Activity"), None);
        assert_eq!(parse_resolve_activity("com.a/activity with space"), None);
    }
}
