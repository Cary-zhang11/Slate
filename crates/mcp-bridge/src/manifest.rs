use crate::tools::{ToolDefinition, ToolRegistry};

pub const MANIFEST_VERSION: u32 = 1;

#[derive(Debug, Default)]
pub struct ToolManifest {
    version: u32,
    registry: ToolRegistry,
}

impl ToolManifest {
    pub fn empty() -> Self {
        Self {
            version: MANIFEST_VERSION,
            registry: ToolRegistry::default(),
        }
    }

    pub fn standard() -> Result<Self, &'static str> {
        let mut manifest = Self::empty();
        for (name, scope) in [
            ("batch_commands", "device.write"),
            ("cancel_task", "task.write"),
            ("device.list", "device.read"),
            ("device.screenshot", "device.read"),
            ("device.tap", "device.write"),
            ("get_task", "task.read"),
            ("input_text", "device.write"),
        ] {
            manifest.register(ToolDefinition::new(name, "standard tool", scope)?)?;
        }
        Ok(manifest)
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn register(&mut self, tool: ToolDefinition) -> Result<(), &'static str> {
        self.registry.register(tool)
    }

    pub fn names(&self) -> Vec<&str> {
        self.registry.names()
    }

    pub fn find(&self, name: &str) -> Option<&ToolDefinition> {
        self.registry.find(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_manifest_has_stable_version() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        assert_eq!(manifest.version(), 1);
    }

    #[test]
    fn tool_names_are_stably_sorted() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        assert_eq!(
            manifest.names(),
            vec![
                "batch_commands",
                "cancel_task",
                "device.list",
                "device.screenshot",
                "device.tap",
                "get_task",
                "input_text"
            ]
        );
    }

    #[test]
    fn tools_keep_required_scopes() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        assert_eq!(
            manifest
                .find("device.tap")
                .map(ToolDefinition::required_scope),
            Some("device.write")
        );
    }
}
