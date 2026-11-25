use crate::manifest::{internal_name, ToolManifest};

/// Minimal JSON-RPC 2.0 request fields needed by the stdio bridge.
/// Unknown methods are answered with an explicit method-not-found error rather
/// than being silently ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpcRequest {
    /// `id` fields carry the raw JSON token (quoted string or bare number) so
    /// responses can echo them byte-for-byte, as JSON-RPC requires. Real hosts
    /// (Claude Code, Codex) send numeric ids.
    Initialize { id: String, protocol: Option<String> },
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

/// Extract the raw JSON token of the request `id` (quoted string with escapes
/// preserved, or a number literal). Numeric ids are what real MCP hosts send;
/// treating them as absent previously made `initialize` look like a
/// notification and the host time out waiting for a response.
fn json_id_field(line: &str) -> Option<String> {
    let needle = "\"id\"";
    let pos = line.find(needle)? + needle.len();
    let rest = line[pos..].trim_start().strip_prefix(':')?.trim_start();
    if let Some(after_quote) = rest.strip_prefix('"') {
        let mut out = String::from("\"");
        let mut escaped = false;
        for ch in after_quote.chars() {
            if escaped {
                out.push('\\');
                out.push(ch);
                escaped = false;
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '"' => {
                    out.push('"');
                    return Some(out);
                }
                _ => out.push(ch),
            }
        }
        return None;
    }
    let token: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    if token.is_empty() || token.ends_with('-') || token == "-" {
        return None;
    }
    Some(token)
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
    let id = json_id_field(trimmed);
    match (method.as_str(), id) {
        ("initialize", Some(id)) => RpcRequest::Initialize {
            id,
            protocol: json_string_field(trimmed, "protocolVersion"),
        },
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

/// Build the initialize result. Per the MCP spec the server echoes the
/// client's requested protocol version when supported; our surface (tools
/// only) is identical across known revisions, so echoing maximizes host
/// interop. Answering an unknown future version instead makes conforming
/// hosts (e.g. Claude Code) drop the connection and time out.
pub fn initialize_response(id: &str, protocol: Option<&str>) -> String {
    let version = protocol.unwrap_or("2025-06-18");
    format!(
        // `listChanged: false` makes it explicit that this server never emits
        // notifications/tools/list_changed: the tool surface is static, so a
        // host that caches tools/list need not subscribe for updates.
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"protocolVersion\":\"{}\",\"capabilities\":{{\"tools\":{{\"listChanged\":false}}}},\"serverInfo\":{{\"name\":\"device-console\",\"version\":\"0.1.0\"}}}}}}",
        id,
        json_escape(version)
    )
}

use crate::tools::{Cancellability, SideEffect};

/// Per-tool input properties beyond the shared session fields. Kept as a
/// static table so schemas are versioned with code, not guessed at runtime.
fn tool_properties(name: &str) -> &'static str {
    match name {
        "device.list" | "get_capabilities" | "get_mirror_stats" => "\"serial\":{\"type\":\"string\"}",
        "device.info" | "device.screenshot" | "list_apps" | "get_device_logs"
        | "get_foreground_app" | "list_elements" => "\"serial\":{\"type\":\"string\"}",
        "device.tap" | "double_tap" | "long_press" => {
            "\"serial\":{\"type\":\"string\"},\"x\":{\"type\":\"integer\"},\"y\":{\"type\":\"integer\"}"
        }
        "go_back" | "hide_keyboard" => "\"serial\":{\"type\":\"string\"}",
        "press_key" => "\"serial\":{\"type\":\"string\"},\"keycode\":{\"type\":\"integer\"}",
        "screen_power" => "\"serial\":{\"type\":\"string\"},\"on\":{\"type\":\"boolean\"}",
        "swipe" | "drag" => "\"serial\":{\"type\":\"string\"},\"fromX\":{\"type\":\"integer\"},\"fromY\":{\"type\":\"integer\"},\"toX\":{\"type\":\"integer\"},\"toY\":{\"type\":\"integer\"}",
        "pinch" => "\"serial\":{\"type\":\"string\"},\"scale\":{\"type\":\"number\"}",
        "input_text" | "set_clipboard" => "\"serial\":{\"type\":\"string\"},\"text\":{\"type\":\"string\"}",
        "launch_app" | "stop_app" | "resolve_app" => "\"serial\":{\"type\":\"string\"},\"package\":{\"type\":\"string\"}",
        "install_app" => "\"serial\":{\"type\":\"string\"},\"apkPath\":{\"type\":\"string\"}",
        "uninstall_app" => "\"serial\":{\"type\":\"string\"},\"package\":{\"type\":\"string\"}",
        "open_url" => "\"serial\":{\"type\":\"string\"},\"url\":{\"type\":\"string\"}",
        "start_recording" | "stop_recording" => "\"serial\":{\"type\":\"string\"},\"taskId\":{\"type\":\"string\"}",
        "get_task" | "cancel_task" => "\"taskId\":{\"type\":\"string\"}",
        "start_simulator" | "stop_simulator" | "delete_simulator" | "create_simulator" => {
            "\"name\":{\"type\":\"string\"}"
        }
        "request_control" | "request_human_action" | "release_control" => "\"serial\":{\"type\":\"string\"},\"reason\":{\"type\":\"string\"}",
        _ => "",
    }
}

/// Full inputSchema object for an internal tool name. Shared by `tools/list`
/// and the coverage report so the published schema never drifts between them.
pub fn tool_input_schema(internal: &str) -> String {
    let props = tool_properties(internal);
    let extra = if props.is_empty() {
        String::new()
    } else {
        format!(",{props}")
    };
    format!(
        "{{\"type\":\"object\",\"properties\":{{\"sessionId\":{{\"type\":\"string\"}},\"controlLease\":{{\"type\":\"string\"}},\"snapshotGeneration\":{{\"type\":\"integer\"}}{extra}}}}}"
    )
}

fn effect_label(effect: SideEffect) -> &'static str {
    match effect {
        SideEffect::ReadOnly => "read-only",
        SideEffect::Mutating => "mutating",
    }
}

fn cancel_label(value: Cancellability) -> &'static str {
    match value {
        Cancellability::NotApplicable => "not-applicable",
        Cancellability::Cancellable => "cancellable",
        Cancellability::NonCancellable => "non-cancellable",
    }
}

pub fn tools_list_response(id: &str, manifest: &ToolManifest) -> String {
    let tools = manifest
        .names()
        .into_iter()
        .filter_map(|name| {
            manifest.find(name).map(|tool| {
                let input_schema = tool_input_schema(internal_name(name));
                format!(
                    "{{\"name\":\"{}\",\"description\":\"{}\",\"inputSchema\":{},\"outputSchema\":{{\"type\":\"object\"}},\"annotations\":{{\"readOnlyHint\":{},\"destructiveHint\":{},\"idempotentHint\":{}}},\"xCapability\":{{\"level\":\"{}\",\"sideEffect\":\"{}\",\"cancellability\":\"{}\",\"requiredScope\":\"{}\"}}}}",
                    json_escape(name),
                    json_escape(tool.description()),
                    input_schema,
                    tool.side_effect() == SideEffect::ReadOnly,
                    tool.required_scope().ends_with(".write") && name.contains("uninstall"),
                    tool.side_effect() == SideEffect::ReadOnly,
                    json_escape(tool.capability()),
                    effect_label(tool.side_effect()),
                    cancel_label(tool.cancellability()),
                    json_escape(tool.required_scope()),
                )
            })
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"tools\":[{}]}}}}",
        id, tools
    )
}

/// Approval fields a host may attach to a tools/call, bound to the tool's
/// required scope on the desktop side. The bridge only extracts/forwards them;
/// `clientInfo` is never trusted as identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallApproval {
    pub session_id: Option<String>,
    pub control_lease: Option<String>,
    pub snapshot_generation: Option<u64>,
    pub approver_expires_at: Option<u64>,
}

/// Extract approval fields from the arguments JSON text. Uses simple field
/// scanning (no serde_json dependency in mcp-bridge) so it works on raw text.
pub fn extract_approval(arguments: &str) -> CallApproval {
    fn string_field(text: &str, key: &str) -> Option<String> {
        let needle = format!("\"{key}\"");
        let pos = text.find(&needle)? + needle.len();
        let rest = &text[pos..];
        let colon = rest.find(':')?;
        let rest = rest[colon + 1..].trim_start();
        if !rest.starts_with('"') { return None; }
        let rest = &rest[1..];
        let mut out = String::new();
        let mut escaped = false;
        for ch in rest.chars() {
            if escaped { out.push(ch); escaped = false; continue; }
            if ch == '\\' { escaped = true; continue; }
            if ch == '"' { return Some(out); }
            out.push(ch);
        }
        None
    }
    fn number_field(text: &str, key: &str) -> Option<u64> {
        let needle = format!("\"{key}\"");
        let pos = text.find(&needle)? + needle.len();
        let rest = &text[pos..];
        let colon = rest.find(':')?;
        let rest = rest[colon + 1..].trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    }
    CallApproval {
        session_id: string_field(arguments, "sessionId"),
        control_lease: string_field(arguments, "controlLease"),
        snapshot_generation: number_field(arguments, "snapshotGeneration"),
        approver_expires_at: number_field(arguments, "approverExpiresAt"),
    }
}

/// Stable, redacted digest of call arguments for audit logs. Sensitive fields
/// (text, apkPath, url, serial) are replaced with their lengths, never values.
pub fn argument_digest(arguments: &str) -> String {
    let mut out = arguments
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    for secret in ["text", "apkPath", "url", "serial"] {
        if let Some(pos) = out.find(&format!("\"{secret}\":")) {
            let start = pos + secret.len() + 3;
            let tail = &out[start..];
            let end = tail.find(|c| c == ',' || c == '}').unwrap_or(tail.len());
            out.replace_range(start..start + end, &format!("<redacted:{}>", end));
        }
    }
    // FNV-1a 64-bit: fast, deterministic, not security-sensitive (audit only).
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in out.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub const ERR_PROTOCOL: i64 = -32600;
pub const ERR_METHOD: i64 = -32601;
pub const ERR_TOOL_UNAVAILABLE: i64 = -32001;

/// Protocol generation boundary. The roadmap targets 2025-11-25 (legacy) and
/// 2026-07-28 (current). The current generation adds per-request `_meta`
/// metadata and `structuredContent` tool results; the legacy surface needs
/// only the initialize handshake. ISO-date version strings compare
/// lexicographically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolGeneration {
    Legacy,
    Current,
}

impl ProtocolGeneration {
    const CURRENT_BOUNDARY: &'static str = "2026-07-28";

    /// Negotiate the generation from the client's requested protocol version.
    pub fn for_protocol(protocol: Option<&str>) -> Self {
        match protocol {
            Some(version) if version >= Self::CURRENT_BOUNDARY => Self::Current,
            _ => Self::Legacy,
        }
    }
}

/// Embed the backend payload as a `structuredContent` object. Tool payloads
/// are JSON objects; anything else is wrapped so the field stays an object
/// (matching the declared `{"type":"object"}` outputSchema).
fn structured_content_json(payload: &str) -> String {
    let trimmed = payload.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        trimmed.to_string()
    } else {
        format!("{{\"value\":{}}}", quote_json(payload))
    }
}

/// Stateful bridge session. Tracks the negotiated protocol generation so
/// per-request metadata and the result shape match the host's dialect.
pub struct BridgeSession {
    generation: ProtocolGeneration,
}

impl BridgeSession {
    pub fn new() -> Self {
        Self {
            generation: ProtocolGeneration::Legacy,
        }
    }

    pub fn generation(&self) -> ProtocolGeneration {
        self.generation
    }

    /// Dispatch one JSON-RPC line to its response, updating generation state
    /// on `initialize`. Unknown methods are answered with method-not-found;
    /// notifications (no id) get no response per JSON-RPC.
    pub fn handle(
        &mut self,
        manifest: &ToolManifest,
        line: &str,
        backend: &dyn Fn(&str, &str) -> Result<String, String>,
    ) -> String {
        match parse_request(line) {
            RpcRequest::Initialize { id, protocol } => {
                self.generation = ProtocolGeneration::for_protocol(protocol.as_deref());
                initialize_response(&id, protocol.as_deref())
            }
            RpcRequest::ToolsList { id } => tools_list_response(&id, manifest),
            RpcRequest::ToolsCall {
                id,
                name,
                arguments,
            } => match manifest.find(&name) {
                None => error_response(
                    Some(&id),
                    ERR_METHOD,
                    &format!("tool not found: {name}"),
                ),
                Some(_) => match backend(&name, &arguments) {
                    Ok(payload) => {
                        // The current generation additionally returns the payload
                        // as `structuredContent`; legacy hosts only read
                        // `content[].text`.
                        let structured = if self.generation == ProtocolGeneration::Current {
                            format!(
                                ",\"structuredContent\":{}",
                                structured_content_json(&payload)
                            )
                        } else {
                            String::new()
                        };
                        format!(
                            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":{}}}]{}}}}}",
                            id,
                            quote_json(&payload),
                            structured
                        )
                    }
                    // Tool *execution* failures — including a human denial or a
                    // required-approval signal — are reported as a tool result
                    // with `isError: true` per the MCP spec, NOT as a JSON-RPC
                    // protocol error. This lets the host/agent see the denial
                    // and react (e.g. retry after approval) instead of treating
                    // it as a transport fault.
                    Err(message) => tool_error_response(&id, &message),
                },
            },
            // A request without an id is a notification (e.g.
            // notifications/initialized): JSON-RPC forbids any response.
            RpcRequest::Unknown { id: None, .. } => String::new(),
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
}

impl Default for BridgeSession {
    fn default() -> Self {
        Self::new()
    }
}

/// Tool-execution error surfaced as an MCP tool result with `isError: true`.
/// The human-readable message stays in `content[].text` so a host shows it to
/// the agent verbatim (e.g. `APPROVAL_REQUIRED: …` or a denial).
pub fn tool_error_response(id: &str, message: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"isError\":true}}}}",
        id,
        quote_json(message)
    )
}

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

/// Dispatch with an IPC backend on a fresh legacy-generation session. The
/// long-running bridge uses a persistent [`BridgeSession`] so the negotiated
/// generation carries across lines.
pub fn handle_line_with_backend(
    manifest: &ToolManifest,
    line: &str,
    backend: &dyn Fn(&str, &str) -> Result<String, String>,
) -> String {
    BridgeSession::new().handle(manifest, line, backend)
}

/// `id` is the raw JSON token captured from the request (or None → null).
pub fn error_response(id: Option<&str>, code: i64, message: &str) -> String {
    let id_field = id.unwrap_or("null");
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
            RpcRequest::Initialize { id: "\"1\"".to_string(), protocol: None }
        );
        assert_eq!(
            parse_request(r#"{"jsonrpc":"2.0","id":"2","method":"tools/call","params":{"name":"device.list"}}"#),
            RpcRequest::ToolsCall {
                id: "\"2\"".to_string(),
                name: "device.list".to_string(),
                arguments: "{}".to_string()
            }
        );
    }

    #[test]
    fn parses_numeric_ids_like_real_hosts() {
        // Claude Code / Codex send numeric ids; they must be captured raw so
        // responses echo them with the same JSON type.
        assert_eq!(
            parse_request(
                r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"claude-code","version":"2.1.220"}}}"#
            ),
            RpcRequest::Initialize {
                id: "0".to_string(),
                protocol: Some("2025-06-18".to_string())
            }
        );
        assert_eq!(
            parse_request(r#"{"jsonrpc":"2.0","id":12,"method":"tools/list"}"#),
            RpcRequest::ToolsList { id: "12".to_string() }
        );
    }

    #[test]
    fn initialize_echoes_client_protocol_version() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let echoed = handle_line(
            &manifest,
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        );
        assert!(echoed.contains("\"id\":0"));
        assert!(echoed.contains("\"protocolVersion\":\"2025-06-18\""));
        // Without a requested version, fall back to a widely supported one.
        let fallback = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
        assert!(fallback.contains("\"protocolVersion\":\"2025-06-18\""));
    }

    #[test]
    fn notifications_get_no_response() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let resp = handle_line(
            &manifest,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        );
        assert!(resp.is_empty());
    }

    #[test]
    fn rejects_invalid_and_unknown() {
        assert_eq!(parse_request("not json"), RpcRequest::Invalid);
        assert_eq!(
            parse_request(r#"{"jsonrpc":"2.0","id":"3","method":"unknown"}"#),
            RpcRequest::Unknown {
                id: Some("\"3\"".to_string()),
                method: "unknown".to_string()
            }
        );
    }

    #[test]
    fn tools_list_contains_manifest_names() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let response = tools_list_response("9", &manifest);
        assert!(response.contains("\"name\":\"slate_list\""));
        assert!(response.contains("\"name\":\"slate_tap\""));
        // Schemas still resolve through the internal-name table.
        assert!(response.contains("\"x\":{\"type\":\"integer\"}"));
    }

    #[test]
    fn escapes_quotes_and_control_chars() {
        assert_eq!(json_escape("a\"b\nc"), "a\\\"b\\nc");
    }

    #[test]
    fn extracts_approval_fields() {
        let approval = extract_approval(
            r#"{"serial":"x","sessionId":"s1","controlLease":"c1","snapshotGeneration":7,"approverExpiresAt":123}"#,
        );
        assert_eq!(approval.session_id.as_deref(), Some("s1"));
        assert_eq!(approval.control_lease.as_deref(), Some("c1"));
        assert_eq!(approval.snapshot_generation, Some(7));
        assert_eq!(approval.approver_expires_at, Some(123));
    }

    #[test]
    fn audit_digest_redacts_secrets_and_is_stable() {
        let a = argument_digest(r#"{"text":"secret password","serial":"SERIAL"}"#);
        let b = argument_digest(r#"{"text":"other","serial":"OTHER"}"#);
        assert_ne!(a, b); // redaction records length so different lengths differ
        assert!(!a.contains("secret"));
        let again = argument_digest(r#"{"text":"secret password","serial":"SERIAL"}"#);
        assert_eq!(a, again);
    }

    #[test]
    fn generation_boundary_splits_at_2026_07_28() {
        assert_eq!(
            ProtocolGeneration::for_protocol(Some("2025-11-25")),
            ProtocolGeneration::Legacy
        );
        assert_eq!(
            ProtocolGeneration::for_protocol(Some("2026-07-28")),
            ProtocolGeneration::Current
        );
        assert_eq!(
            ProtocolGeneration::for_protocol(Some("2026-07-28-draft")),
            ProtocolGeneration::Current
        );
        assert_eq!(ProtocolGeneration::for_protocol(None), ProtocolGeneration::Legacy);
    }

    #[test]
    fn session_negotiates_generation_on_initialize() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let ok = |_: &str, _: &str| Ok(r#"{"ok":true}"#.to_string());

        let mut legacy = BridgeSession::new();
        legacy.handle(
            &manifest,
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
            &ok,
        );
        assert_eq!(legacy.generation(), ProtocolGeneration::Legacy);
        let resp = legacy.handle(
            &manifest,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"slate_list","arguments":{}}}"#,
            &ok,
        );
        assert!(resp.contains("\"result\""));
        assert!(!resp.contains("structuredContent"));

        let mut current = BridgeSession::new();
        current.handle(
            &manifest,
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2026-07-28"}}"#,
            &ok,
        );
        assert_eq!(current.generation(), ProtocolGeneration::Current);
        let resp = current.handle(
            &manifest,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"slate_list","arguments":{}}}"#,
            &ok,
        );
        assert!(resp.contains("\"structuredContent\":{\"ok\":true}"));
    }

    #[test]
    fn current_generation_wraps_non_object_payloads() {
        assert_eq!(
            structured_content_json("not json"),
            "{\"value\":\"not json\"}"
        );
        assert_eq!(structured_content_json("{\"a\":1}"), "{\"a\":1}");
    }

    #[test]
    fn request_meta_is_tolerated() {
        // New-generation hosts attach `params._meta` (e.g. progressToken); it
        // must not break tool dispatch.
        let manifest = ToolManifest::standard().expect("valid manifest");
        let resp = handle_line_with_backend(
            &manifest,
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"slate_list","arguments":{},"_meta":{"progressToken":"abc"}}}"#,
            &|_, _| Ok(r#"{"serial":"S1","usable":true}"#.to_string()),
        );
        assert!(resp.contains("\"result\""));
        assert!(resp.contains("slate_list") || resp.contains("usable"));
    }

    #[test]
    fn handle_line_covers_all_methods() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let init = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":"1","method":"initialize"}"#);
        assert!(init.contains("\"protocolVersion\""));
        let list = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":"2","method":"tools/list"}"#);
        assert!(list.contains("slate_list"));
        // Without a desktop backend the call is a *tool* error (isError, not a
        // JSON-RPC protocol error) so hosts surface it to the agent.
        let call = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":"3","method":"tools/call","params":{"name":"slate_list","arguments":{}}}"#);
        assert!(call.contains("\"isError\":true"));
        assert!(call.contains("desktop command service"));
        let ok = handle_line_with_backend(
            &manifest,
            r#"{"jsonrpc":"2.0","id":"5","method":"tools/call","params":{"name":"slate_list","arguments":{}}}"#,
            &|name, _| Ok(format!("{{\"tool\":\"{name}\"}}")),
        );
        assert!(ok.contains("\"result\""));
        assert!(ok.contains("slate_list"));
        // Unknown / unprefixed tool names never reach the backend.
        let unknown_tool = handle_line_with_backend(
            &manifest,
            r#"{"jsonrpc":"2.0","id":"6","method":"tools/call","params":{"name":"device.list","arguments":{}}}"#,
            &|_, _| panic!("backend must not be called for unknown tools"),
        );
        assert!(unknown_tool.contains("tool not found: device.list"));
        let unknown = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":"4","method":"nope"}"#);
        assert!(unknown.contains(&format!("\"code\":{ERR_METHOD}")));
        let invalid = handle_line(&manifest, "garbage");
        assert!(invalid.contains(&format!("\"code\":{ERR_PROTOCOL}")));
    }

    #[test]
    fn human_denial_is_reported_as_tool_error_not_protocol_error() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let denied = handle_line_with_backend(
            &manifest,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"slate_uninstall_app","arguments":{"package":"x"}}}"#,
            &|_, _| Err("tool denied by human; will not execute".to_string()),
        );
        // Result-shaped (not `error`), flagged isError, message preserved.
        assert!(denied.contains("\"result\""));
        assert!(!denied.contains("\"error\":{"));
        assert!(denied.contains("\"isError\":true"));
        assert!(denied.contains("denied by human"));
    }

    #[test]
    fn approval_required_signal_reaches_the_agent() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let resp = handle_line_with_backend(
            &manifest,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"slate_uninstall_app","arguments":{}}}"#,
            &|_, _| {
                Err("APPROVAL_REQUIRED: request=req-1 expiresAt=99 · approve in GUI then retry"
                    .to_string())
            },
        );
        assert!(resp.contains("\"isError\":true"));
        // The request id survives so the host can drive approval and retry.
        assert!(resp.contains("req-1"));
    }

    #[test]
    fn capabilities_do_not_advertise_list_changed() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let init = handle_line(&manifest, r#"{"jsonrpc":"2.0","id":0,"method":"initialize"}"#);
        // Static surface: hosts must not wait for tools/list_changed.
        assert!(init.contains("\"tools\":{\"listChanged\":false}"));
    }

    #[test]
    fn unknown_tool_is_not_a_silent_success() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let resp = handle_line_with_backend(
            &manifest,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"slate_does_not_exist","arguments":{}}}"#,
            &|_, _| panic!("backend must not run for unknown tools"),
        );
        // Unknown tool = protocol-level method error; the host must not think
        // an unadvertised tool executed.
        assert!(resp.contains("\"error\":{"));
        assert!(resp.contains(&format!("\"code\":{ERR_METHOD}")));
    }
}
