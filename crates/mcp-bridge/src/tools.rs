/// Whether a tool changes device/app state (affects approval requirements).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideEffect {
    ReadOnly,
    Mutating,
}

/// Whether an in-flight call can be cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancellability {
    NotApplicable,
    Cancellable,
    NonCancellable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDefinition {
    name: String,
    description: String,
    required_scope: String,
    side_effect: SideEffect,
    cancellability: Cancellability,
    /// Capability level declared by the host (e.g. "basic", "elevated").
    capability: String,
}

impl ToolDefinition {
    /// Derive annotations from scope: `*.read` → read-only; task tools are
    /// cancellable; mutating scopes require a grant.
    fn annotate(mut self) -> Self {
        self.side_effect = if self.required_scope.ends_with(".read") {
            SideEffect::ReadOnly
        } else {
            SideEffect::Mutating
        };
        self.cancellability = if self.name.starts_with("task.") || self.name == "cancel_task" {
            Cancellability::Cancellable
        } else if self.side_effect == SideEffect::ReadOnly {
            Cancellability::NotApplicable
        } else {
            Cancellability::NonCancellable
        };
        self
    }

    pub fn with_capability(mut self, capability: impl Into<String>) -> Self {
        self.capability = capability.into();
        self
    }

    pub fn side_effect(&self) -> SideEffect {
        self.side_effect
    }

    pub fn cancellability(&self) -> Cancellability {
        self.cancellability
    }

    pub fn capability(&self) -> &str {
        &self.capability
    }
}

impl ToolDefinition {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        required_scope: impl Into<String>,
    ) -> Result<Self, &'static str> {
        let name = name.into();
        let description = description.into();
        let required_scope = required_scope.into();
        if name.trim().is_empty() {
            return Err("tool name must not be empty");
        }
        if description.trim().is_empty() {
            return Err("tool description must not be empty");
        }
        if required_scope.trim().is_empty() {
            return Err("tool scope must not be empty");
        }
        Ok(Self {
            name,
            description,
            required_scope,
            side_effect: SideEffect::ReadOnly,
            cancellability: Cancellability::NotApplicable,
            capability: "basic".to_string(),
        }
        .annotate())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn required_scope(&self) -> &str {
        &self.required_scope
    }
}

#[derive(Debug, Default)]
pub struct ToolRegistry {
    tools: Vec<ToolDefinition>,
}

impl ToolRegistry {
    pub fn register(&mut self, tool: ToolDefinition) -> Result<(), &'static str> {
        if self
            .tools
            .iter()
            .any(|existing| existing.name() == tool.name())
        {
            return Err("tool name already registered");
        }
        let position = self
            .tools
            .iter()
            .position(|existing| existing.name() > tool.name())
            .unwrap_or(self.tools.len());
        self.tools.insert(position, tool);
        Ok(())
    }

    pub fn find(&self, name: &str) -> Option<&ToolDefinition> {
        self.tools.iter().find(|tool| tool.name() == name)
    }

    pub fn names(&self) -> Vec<&str> {
        self.tools.iter().map(ToolDefinition::name).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str) -> ToolDefinition {
        ToolDefinition::new(name, "description", "device.read").expect("valid tool")
    }

    #[test]
    fn rejects_empty_tool_fields() {
        assert!(ToolDefinition::new(" ", "description", "scope").is_err());
        assert!(ToolDefinition::new("name", " ", "scope").is_err());
        assert!(ToolDefinition::new("name", "description", " ").is_err());
    }

    #[test]
    fn rejects_duplicate_tool_names() {
        let mut registry = ToolRegistry::default();
        registry.register(tool("device.list")).expect("first tool");
        assert!(registry.register(tool("device.list")).is_err());
    }

    #[test]
    fn finds_registered_tool() {
        let mut registry = ToolRegistry::default();
        registry.register(tool("device.list")).expect("valid tool");
        assert_eq!(
            registry
                .find("device.list")
                .map(ToolDefinition::required_scope),
            Some("device.read")
        );
        assert_eq!(registry.names(), vec!["device.list"]);
    }
}
