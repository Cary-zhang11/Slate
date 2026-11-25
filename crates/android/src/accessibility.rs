use std::collections::HashMap;

/// Maximum accepted UIAutomator XML size. Real dumps are tens of KB; capping
/// at 2 MiB prevents a hostile or runaway dump from consuming unbounded memory.
pub const MAX_XML_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNode {
    pub class: String,
    pub text: String,
    pub content_desc: String,
    pub resource_id: String,
    pub package: String,
    pub bounds: String,
    pub clickable: bool,
    pub scrollable: bool,
    pub password: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTree {
    pub nodes: Vec<UiNode>,
    pub rotation: String,
}

/// Parse the XML produced by `uiautomator dump`.
///
/// Security rules from the roadmap: reject DOCTYPE / ENTITY declarations
/// (no external entities), enforce a byte limit, and never fail open with a
/// partial tree that silently omits nodes.
pub fn parse_uiautomator_xml(xml: &str) -> Result<ParsedTree, String> {
    if xml.len() > MAX_XML_BYTES {
        return Err(format!(
            "accessibility dump exceeds {} bytes",
            MAX_XML_BYTES
        ));
    }
    let upper = xml.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
        return Err("accessibility dump contains a DTD/entity declaration".to_string());
    }

    let rotation = attr_value(xml, "rotation").unwrap_or_default();
    let mut nodes = Vec::new();
    let mut cursor = 0usize;
    while let Some(open) = xml[cursor..].find("<node").map(|i| cursor + i) {
        let tag_end = xml[open..]
            .find('>')
            .map(|i| open + i)
            .ok_or_else(|| "unterminated node tag".to_string())?;
        let tag = &xml[open..tag_end];
        if is_self_closing(xml, tag_end) {
            cursor = tag_end + 2;
        } else {
            cursor = tag_end + 1;
        }
        let attrs = parse_attrs(tag);
        nodes.push(UiNode {
            class: attrs.get("class").cloned().unwrap_or_default(),
            text: attrs.get("text").cloned().unwrap_or_default(),
            content_desc: attrs.get("content-desc").cloned().unwrap_or_default(),
            resource_id: attrs.get("resource-id").cloned().unwrap_or_default(),
            package: attrs.get("package").cloned().unwrap_or_default(),
            bounds: attrs.get("bounds").cloned().unwrap_or_default(),
            clickable: attrs.get("clickable").map(String::as_str) == Some("true"),
            scrollable: attrs.get("scrollable").map(String::as_str) == Some("true"),
            password: attrs.get("password").map(String::as_str) == Some("true"),
            enabled: attrs
                .get("enabled")
                .map(String::as_str)
                .map(|v| v != "false")
                .unwrap_or(true),
        });
    }
    Ok(ParsedTree { nodes, rotation })
}

fn is_self_closing(xml: &str, tag_end: usize) -> bool {
    tag_end > 0 && xml.as_bytes().get(tag_end.wrapping_sub(1)) == Some(&b'/')
}

fn attr_value(xml: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = xml.find(&needle)? + needle.len();
    let end = xml[start..].find('"')? + start;
    Some(xml[start..end].to_string())
}

fn parse_attrs(tag: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    let mut rest = tag;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim().trim_start_matches('<').trim();
        rest = &rest[eq + 1..];
        if !rest.starts_with('"') {
            break;
        }
        rest = &rest[1..];
        let Some(end) = rest.find('"') else {
            break;
        };
        if !key.is_empty() {
            attrs.insert(key.to_string(), rest[..end].to_string());
        }
        rest = &rest[end + 1..];
    }
    attrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nodes_and_ignores_hierarchy_wrapper() {
        let xml = "<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation=\"1\"><node index=\"0\" text=\"Hi\" class=\"android.widget.TextView\" package=\"com.a\" bounds=\"[0,0][10,10]\" clickable=\"true\" enabled=\"false\"/></hierarchy>";
        let tree = parse_uiautomator_xml(xml).expect("valid xml");
        assert_eq!(tree.rotation, "1");
        assert_eq!(tree.nodes.len(), 1);
        assert_eq!(tree.nodes[0].text, "Hi");
        assert_eq!(tree.nodes[0].class, "android.widget.TextView");
        assert!(tree.nodes[0].clickable);
        assert!(!tree.nodes[0].enabled);
    }

    #[test]
    fn rejects_doctype_and_entity() {
        let xml = "<!DOCTYPE hierarchy [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><hierarchy></hierarchy>";
        assert!(parse_uiautomator_xml(xml).is_err());
    }

    #[test]
    fn rejects_oversized_dump() {
        let xml = format!("<hierarchy>{}</hierarchy>", "x".repeat(MAX_XML_BYTES));
        assert!(parse_uiautomator_xml(&xml).is_err());
    }

    #[test]
    fn handles_empty_tree_without_failing() {
        let tree = parse_uiautomator_xml("<hierarchy rotation=\"0\"></hierarchy>").expect("valid");
        assert!(tree.nodes.is_empty());
    }
}
