/// Parse the stdout of `pm list packages` into package names.
///
/// The command emits one `package:<name>` per line. Blank lines and malformed
/// entries are ignored rather than guessed; package names are validated with a
/// conservative character set so device output cannot inject display markup.
pub fn parse_package_list(output: &str) -> Vec<String> {
    let mut packages = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        let Some(name) = line.strip_prefix("package:") else {
            continue;
        };
        let name = name.trim();
        if is_valid_package_name(name) && !packages.iter().any(|existing| existing == name) {
            packages.push(name.to_string());
        }
    }
    packages.sort();
    packages
}

fn is_valid_package_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_')
        && name.split('.').all(|segment| !segment.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_typical_pm_output() {
        let output = "package:com.android.chrome\r\npackage:com.example.app\n\n";
        assert_eq!(
            parse_package_list(output),
            vec!["com.android.chrome", "com.example.app"]
        );
    }

    #[test]
    fn ignores_malformed_and_duplicate_entries() {
        let output = "package:\npackage:bad..name\npackage:com.bad name\npackage:com.a\npackage:com.a\nother:com.b";
        assert_eq!(parse_package_list(output), vec!["com.a"]);
    }
}
