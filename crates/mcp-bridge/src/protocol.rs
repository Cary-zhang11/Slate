use crate::manifest::ToolManifest;

/// Minimal JSON-RPC 2.0 request fields needed by the stdio bridge.
/// Unknown methods are answered with an explicit method-not-found error rather
/// than being silently ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpcRequest {
    Initialize { id: String },
    ToolsList { id: String },
    ToolsCall { id: String, name: String, arguments: String },
    Unknown { id: Option<String>, method: String },
    Invalid,
}

fn json_string_field(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = line.find(&needle)? + needle.len();
    let rest = &line[pos..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let rest = &rest[1..];
    let mut result = String::new();
    let mut escaped = false;
    for ch in rest.chars() {
        if escaped {
            result.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            return Some(result);
        }
        result.push(ch);
    }
    None
}

/// Extract a raw JSON value (object/array) following a top-level key.
fn json_raw_field(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = line.find(&needle)? + needle.len();
    let rest = &line[pos..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let open = rest.chars().next()?;
    if open != '{' && open != '[' {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in rest.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' | '[' => depth += 1,
            '}' | ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(rest[..=idx].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

pub fn parse_request(line: &str) -> RpcRequest {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') || !trimmed.contains("jsonrpc") {
        return RpcRequest::Invalid;
    }
    let method = match json_string_field(trimmed, "method") {
        Some(value) => value,
        None => return RpcRequest::Invalid,
    };
    let id = json_string_field(trimmed, "id");
    match (method.as_str(), id) {
        ("initialize", Some(id)) => RpcRequest::Initialize { id },
        ("tools/list", Some(id)) => RpcRequest::ToolsList { id },
        ("tools/call", Some(id)) => {
            let name = json_string_field(trimmed, "name").unwrap_or_default();
            let arguments = json_raw_field(trimmed, "arguments").unwrap_or_else(|| "{}".to_string());
            RpcRequest::ToolsCall {
                id,
                name,
                arguments,
            }
        }
        (method, id) => RpcRequest::Unknown {
            id,
            method: method.to_string(),
        },
    }
}

/// Wrap a JSON text as a JSON string literal (for MCP `content[].text`).
fn quote_json(payload: &str) -> String {
    format!("\"{}\"", json_escape(payload))
}

/// Escape a string for JSON output. Control characters are escaped so log/text
/// content cannot break protocol framing.
pub fn json_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn initialize_response(id: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":\"{}\",\"result\":{{\"protocolVersion\":\"2026-07-28\",\"capabilities\":{{\"tools\":{{}}}},\"serverInfo\":{{\"name\":\"device-console\",\"version\":\"0.1.0\"}}}}}}",
        json_escape(id)
    )
}

pub fn tools_list_response(id: &str, manifest: &ToolManifest) -> String {
    let tools = manifest
        .names()
        .into_iter()
        .filter_map(|name| {
            manifest.find(name).map(|_tool| {
                format!(
                    "{{\"name\":\"{}\",\"description\":\"{}\",\"inputSchema\":{{\"type\":\"object\",\"properties\":{{}}}}}}",
                    json_escape(name),
                    json_escape("Tool scope declared in manifest; execution requires GUI command authorization")
                )
            })
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":\"{}\",\"result\":{{\"tools\":[{}]}}}}",
        json_escape(id),
        tools
    )
}

pub const ERR_PROTOCOL: i64 = -32600;
pub const ERR_METHOD: i64 = -32601;
pub const ERR_TOOL_UNAVAILABLE: i64 = -32001;

/// Dispatch one JSON-RPC line to its response. Pure function so the entire
/// bridge behavior is unit-testable without spawning a process.
///
/// `tools/call` is rejected until the desktop command-service IPC exists:
/// no unimplemented capability is presented as working.
pub fn handle_line(manifest: &ToolManifest, line: &str) -> String {
    handle_line_with_backend(manifest, line, &|_, _| {
        Err("tool execution requires a connected desktop command service".to_string())
    })
}

/// Dispatch with an IPC backend. The backend receives (tool name, arguments
/// JSON) and returns either a JSON result or an error message.
pub fn handle_line_with_backend(
    manifest: &ToolManifest,
    line: &str,
    backend: &dyn Fn(&str, &str) -> Result<String, String>,
) -> String {
    match parse_request(line) {
        RpcRequest::Initialize { id } => initialize_response(&id),
        RpcRequest::ToolsList { id } => tools_list_response(&id, manifest),
        RpcRequest::ToolsCall {
            id,
            name,
            arguments,
        } => match backend(&name, &arguments) {
            Ok(payload) => format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":\"{}\",\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":{}}}]}}}}",
                json_escape(&id),
                quote_json(&payload)
            ),
            Err(message) => error_response(Some(&id), ERR_TOOL_UNAVAILABLE, &message),
        },
        RpcRequest::Unknown { id, method } => error_response(
            id.as_deref(),
            ERR_METHOD,
            &format!("method not available: {method}"),
        ),
        RpcRequest::Invalid => {
            error_response(None, ERR_PROTOCOL, "invalid JSON-RPC request")
        }
    }
}

pub fn error_response(id: Option<&str>, code: i64, message: &str) -> String {
    let id_field = match id {
        Some(value) => format!("\"{}\"", json_escape(value)),
        None => "null".to_string(),
    };
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id_field},\"error\":{{\"code\":{code},\"message\":\"{}\"}}}}",
        json_escape(message)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_requests() {
        assert_eq!(
            parse_request(r#"{"jsonrpc":"2.0","id":"1","method":"initialize"}"#),
            RpcRequest::Initialize { id: "1".to_string() }
        );
        assert_eq!(
            parse_request(r#"{"jsonrpc":"2.0","id":"2","method":"tools/call","params":{"name":"device.list"}}"#),
            RpcRequest::ToolsCall {
                id: "2".to_string(),
                name: "device.list".to_string(),
                arguments: "{}".to_string()
            }
        );
    }

    #[test]
    fn rejects_invalid_and_unknown() {
        assert_eq!(parse_request("not json"), RpcRequest::Invalid);
        assert_eq!(
            parse_request(r#"{"jsonrpc":"2.0","id":"3","method":"unknown"}"#),
            RpcRequest::Unknown {
                id: Some("3".to_string()),
                method: "unknown".to_string()
            }
        );
    }

    #[test]
    fn tools_list_contains_manifest_names() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let response = tools_list_response("9", &manifest);
        assert!(response.contains("\"name\":\"device.list\""));
        assert!(response.contains("\"name\":\"device.tap\""));
    }

    #[test]
    fn escapes_quotes_and_control_chars() {
        assert_eq!(json_escape("a\"b\nc"), "a\\\"b\\nc");
    }

    #[test]
    fn handle_line_covers_all_methods() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let init = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":"1","method":"initialize"}"#);
        assert!(init.contains("\"protocolVersion\""));
        let list = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":"2","method":"tools/list"}"#);
        assert!(list.contains("device.list"));
        let call = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":"3","method":"tools/call","params":{"name":"device.list","arguments":{}}}"#);
        assert!(call.contains(&format!("\"code\":{ERR_TOOL_UNAVAILABLE}")));
        let ok = handle_line_with_backend(
            &manifest,
            r#"{"jsonrpc":"2.0","id":"5","method":"tools/call","params":{"name":"device.list","arguments":{}}}"#,
            &|name, _| Ok(format!("{{\"tool\":\"{name}\"}}")),
        );
        assert!(ok.contains("\"result\""));
        assert!(ok.contains("device.list"));
        let unknown = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":"4","method":"nope"}"#);
        assert!(unknown.contains(&format!("\"code\":{ERR_METHOD}")));
        let invalid = handle_line(&manifest, "garbage");
        assert!(invalid.contains(&format!("\"code\":{ERR_PROTOCOL}")));
    }
}
