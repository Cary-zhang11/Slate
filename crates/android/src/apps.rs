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

/// Dimensions from a PNG's IHDR chunk. Returns `None` for malformed headers so
/// a bad capture is reported rather than shown with guessed dimensions.
pub fn parse_png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 24 || bytes[..8] != MAGIC {
        return None;
    }
    if &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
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

    #[test]
    fn parses_png_ihdr_dimensions() {
        let mut png = vec![0u8; 24];
        png[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        png[12..16].copy_from_slice(b"IHDR");
        png[16..20].copy_from_slice(&1080u32.to_be_bytes());
        png[20..24].copy_from_slice(&2340u32.to_be_bytes());
        assert_eq!(parse_png_size(&png), Some((1080, 2340)));
    }

    #[test]
    fn rejects_non_png_and_short_header() {
        assert_eq!(parse_png_size(b"not a png at all!!!!!!!!"), None);
        assert_eq!(parse_png_size(&[0x89, b'P']), None);
    }
}
