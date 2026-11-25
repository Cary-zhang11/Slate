use std::collections::HashMap;

use device_console_domain::error::ConsoleError;
use device_console_domain::identity::SessionId;

use crate::lease::ControlLease;
use crate::operation::OperationLedger;
use crate::permission::CallerGrant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDefinition {
    name: String,
    required_scope: String,
    mutating: bool,
}

impl CommandDefinition {
    pub fn new(
        name: impl Into<String>,
        required_scope: impl Into<String>,
        mutating: bool,
    ) -> Result<Self, &'static str> {
        let name = name.into();
        let required_scope = required_scope.into();
        if name.trim().is_empty() {
            return Err("command name must not be empty");
        }
        if required_scope.trim().is_empty() {
            return Err("command scope must not be empty");
        }
        Ok(Self {
            name,
            required_scope,
            mutating,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Debug, Default)]
pub struct CommandService {
    commands: HashMap<String, CommandDefinition>,
    ledger: OperationLedger,
}

impl CommandService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, definition: CommandDefinition) -> Result<(), ConsoleError> {
        if self.commands.contains_key(definition.name()) {
            return Err(ConsoleError::InvalidInput("command already registered"));
        }
        self.commands
            .insert(definition.name().to_string(), definition);
        Ok(())
    }

    /// Whether a command is registered, without executing it or mutating the
    /// operation ledger. Used by product-side authorization checks.
    pub fn contains(&self, command_name: &str) -> bool {
        self.commands.contains_key(command_name)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn invoke(
        &mut self,
        command_name: &str,
        grant: &CallerGrant,
        session_id: &SessionId,
        holder: &str,
        lease: Option<&ControlLease>,
        operation_id: Option<&str>,
        now: u64,
    ) -> Result<(), ConsoleError> {
        let definition = self
            .commands
            .get(command_name)
            .ok_or(ConsoleError::InvalidInput("unknown command"))?;

        if !grant.allows(session_id, &definition.required_scope) {
            return Err(ConsoleError::PermissionDenied("caller grant lacks scope"));
        }

        if definition.mutating {
            let operation_id =
                operation_id.ok_or(ConsoleError::InvalidInput("operationId is required"))?;
            let lease = lease.ok_or(ConsoleError::PermissionDenied("control lease is required"))?;
            if !lease.matches(session_id, holder, now) {
                return Err(ConsoleError::SessionClosed("control lease is not valid"));
            }
            self.ledger
                .begin(operation_id, holder)
                .map_err(|_| ConsoleError::InvalidInput("operation already exists"))?;
        }

        Ok(())
    }

    pub fn cancel(&mut self, operation_id: &str, holder: &str) -> Result<bool, ConsoleError> {
        self.ledger
            .cancel(operation_id, holder)
            .map_err(|_| ConsoleError::PermissionDenied("only the owning holder may cancel"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> CommandService {
        let mut service = CommandService::new();
        service
            .register(
                CommandDefinition::new("device.list", "device.read", false).expect("valid command"),
            )
            .expect("register read");
        service
            .register(
                CommandDefinition::new("device.tap", "device.write", true).expect("valid command"),
            )
            .expect("register write");
        service
    }

    fn session() -> SessionId {
        SessionId::new("session-1").expect("valid session")
    }

    fn grant(scopes: &[&str]) -> CallerGrant {
        CallerGrant::new(session(), "opaque-token", scopes.iter().copied()).expect("valid grant")
    }

    fn lease() -> ControlLease {
        ControlLease::new(session(), "gui", 100).expect("valid lease")
    }

    #[test]
    fn read_command_requires_only_scope() {
        let mut service = service();
        let result = service.invoke(
            "device.list",
            &grant(&["device.read"]),
            &session(),
            "gui",
            None,
            None,
            1,
        );
        assert!(result.is_ok());
    }

    #[test]
    fn rejects_command_outside_grant() {
        let mut service = service();
        let result = service.invoke(
            "device.tap",
            &grant(&["device.read"]),
            &session(),
            "gui",
            Some(&lease()),
            Some("op-1"),
            1,
        );
        assert_eq!(
            result,
            Err(ConsoleError::PermissionDenied("caller grant lacks scope"))
        );
    }

    #[test]
    fn mutating_command_requires_operation_and_lease() {
        let mut service = service();
        let grant = grant(&["device.write"]);
        assert_eq!(
            service.invoke("device.tap", &grant, &session(), "gui", None, None, 1),
            Err(ConsoleError::InvalidInput("operationId is required"))
        );
        assert_eq!(
            service.invoke(
                "device.tap",
                &grant,
                &session(),
                "gui",
                None,
                Some("op-1"),
                1
            ),
            Err(ConsoleError::PermissionDenied("control lease is required"))
        );
        assert!(service
            .invoke(
                "device.tap",
                &grant,
                &session(),
                "gui",
                Some(&lease()),
                Some("op-1"),
                1
            )
            .is_ok());
    }

    #[test]
    fn duplicate_operation_ids_are_rejected() {
        let mut service = service();
        let grant = grant(&["device.write"]);
        service
            .invoke(
                "device.tap",
                &grant,
                &session(),
                "gui",
                Some(&lease()),
                Some("op-1"),
                1,
            )
            .expect("first operation");
        assert_eq!(
            service.invoke(
                "device.tap",
                &grant,
                &session(),
                "gui",
                Some(&lease()),
                Some("op-1"),
                1
            ),
            Err(ConsoleError::InvalidInput("operation already exists"))
        );
    }
}
