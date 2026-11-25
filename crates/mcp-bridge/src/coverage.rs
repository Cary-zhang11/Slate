//! Schema / capability coverage report.
//!
//! Cross-checks what the bridge *declares* (tools/list manifest) against what
//! the desktop command service *actually dispatches* over IPC. A tool that is
//! advertised but unhandled is a contract violation: the host sees a callable
//! tool that fails at runtime. This module makes that check mechanical instead
//! of a code review ritual.
//!
//! The report is produced from two inputs so it stays honest:
//! - `manifest`: the published `slate_*` tool surface (names, scopes, schemas).
//! - `handled`: the set of internal names the desktop `execute_tool` matches on,
//!   supplied by the desktop crate from its dispatch table.

use crate::manifest::{internal_name, ToolManifest};
use crate::protocol::tool_input_schema;
use crate::tools::{Cancellability, SideEffect};

/// One row of the coverage report, mirroring the published tool schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageRow {
    pub name: String,
    pub capability: String,
    pub required_scope: String,
    pub side_effect: &'static str,
    pub cancellability: &'static str,
    pub has_schema: bool,
    /// Whether the desktop dispatch table handles this tool.
    pub handled: bool,
}

impl CoverageRow {
    pub fn is_ok(&self) -> bool {
        self.handled && self.has_schema
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageReport {
    pub rows: Vec<CoverageRow>,
    /// Tools declared in the manifest but not handled by the dispatch table.
    pub unhandled: Vec<String>,
    /// Dispatch entries with no matching manifest tool (dead code / typo).
    pub undeclared: Vec<String>,
}

impl CoverageReport {
    pub fn total(&self) -> usize {
        self.rows.len()
    }

    pub fn handled_count(&self) -> usize {
        self.rows.iter().filter(|row| row.handled).count()
    }

    /// True when every declared tool is handled and nothing is dispatched
    /// without being declared.
    pub fn is_consistent(&self) -> bool {
        self.unhandled.is_empty() && self.undeclared.is_empty()
    }

    /// Human-readable summary for CI logs and the coverage docs.
    pub fn render_text(&self) -> String {
        let mut out = String::new();
        out.push_str("MCP tool coverage report\n");
        out.push_str(&format!(
            "declared: {}  handled: {}  unhandled: {}  undeclared: {}\n",
            self.total(),
            self.handled_count(),
            self.unhandled.len(),
            self.undeclared.len()
        ));
        out.push_str(&format!(
            "status: {}\n\n",
            if self.is_consistent() {
                "CONSISTENT"
            } else {
                "INCONSISTENT"
            }
        ));
        out.push_str("name\tcapability\tscope\tsideEffect\tcancellability\thandled\n");
        for row in &self.rows {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                row.name,
                row.capability,
                row.required_scope,
                row.side_effect,
                row.cancellability,
                if row.handled { "yes" } else { "NO" }
            ));
        }
        if !self.unhandled.is_empty() {
            out.push_str("\nunhandled (declared, not dispatched):\n");
            for name in &self.unhandled {
                out.push_str(&format!("  - {name}\n"));
            }
        }
        if !self.undeclared.is_empty() {
            out.push_str("\nundeclared (dispatched, not declared):\n");
            for name in &self.undeclared {
                out.push_str(&format!("  - {name}\n"));
            }
        }
        out
    }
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

/// Build the report. `handled` holds internal names (`device.tap`,
/// `batch_commands`, …) as matched by the desktop dispatch table; external
/// `slate_*` names are normalized so either form may be passed.
pub fn build_report(manifest: &ToolManifest, handled: &[&str]) -> CoverageReport {
    let handled_internal: Vec<String> = handled
        .iter()
        .map(|name| internal_name(name).to_string())
        .collect();

    let mut rows = Vec::new();
    let mut unhandled = Vec::new();
    for name in manifest.names() {
        let Some(tool) = manifest.find(name) else {
            continue;
        };
        let internal = internal_name(name);
        let schema = tool_input_schema(internal);
        let has_schema = schema.starts_with("{\"type\":\"object\"");
        let is_handled = handled_internal.iter().any(|item| item == internal);
        if !is_handled {
            unhandled.push(name.to_string());
        }
        rows.push(CoverageRow {
            name: name.to_string(),
            capability: tool.capability().to_string(),
            required_scope: tool.required_scope().to_string(),
            side_effect: effect_label(tool.side_effect()),
            cancellability: cancel_label(tool.cancellability()),
            has_schema,
            handled: is_handled,
        });
    }

    let mut undeclared = Vec::new();
    for internal in &handled_internal {
        let declared = manifest.names().into_iter().any(|name| internal_name(name) == internal);
        if !declared && !undeclared.contains(internal) {
            undeclared.push(internal.clone());
        }
    }

    CoverageReport {
        rows,
        unhandled,
        undeclared,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_internal(manifest: &ToolManifest) -> Vec<String> {
        manifest
            .names()
            .into_iter()
            .map(|name| internal_name(name).to_string())
            .collect()
    }

    #[test]
    fn consistent_when_every_declared_tool_is_handled() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let internals = all_internal(&manifest);
        let handled: Vec<&str> = internals.iter().map(String::as_str).collect();
        let report = build_report(&manifest, &handled);
        assert!(report.is_consistent());
        assert_eq!(report.total(), 62);
        assert_eq!(report.handled_count(), 62);
        assert!(report.rows.iter().all(CoverageRow::is_ok));
    }

    #[test]
    fn flags_declared_but_unhandled_tool() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let internals = all_internal(&manifest);
        // Drop one handler to simulate a missing dispatch branch.
        let handled: Vec<&str> = internals
            .iter()
            .map(String::as_str)
            .filter(|name| *name != "device.screenshot")
            .collect();
        let report = build_report(&manifest, &handled);
        assert!(!report.is_consistent());
        assert_eq!(report.unhandled, vec!["slate_screenshot".to_string()]);
    }

    #[test]
    fn flags_undeclared_dispatch_entry() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let mut handled = all_internal(&manifest);
        handled.push("legacy_ghost_tool".to_string());
        let handled: Vec<&str> = handled.iter().map(String::as_str).collect();
        let report = build_report(&manifest, &handled);
        assert!(!report.is_consistent());
        assert!(report.undeclared.contains(&"legacy_ghost_tool".to_string()));
    }

    #[test]
    fn accepts_external_names_as_handled_input() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        // `slate_tap` must normalize to `device.tap` before comparison.
        let handled = ["slate_tap"];
        let report = build_report(&manifest, &handled);
        let row = report.rows.iter().find(|r| r.name == "slate_tap").expect("row");
        assert!(row.handled);
    }

    #[test]
    fn renders_ids_side_effect_and_scope() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let internals = all_internal(&manifest);
        let handled: Vec<&str> = internals.iter().map(String::as_str).collect();
        let text = build_report(&manifest, &handled).render_text();
        assert!(text.contains("status: CONSISTENT"));
        assert!(text.contains("slate_uninstall_app"));
        assert!(text.contains("mutating"));
        assert!(text.contains("read-only"));
    }
}
