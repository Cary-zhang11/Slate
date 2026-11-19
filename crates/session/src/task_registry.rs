use std::collections::HashMap;

use device_console_domain::identity::{HostId, SessionId, TaskId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TaskRecord {
    host: HostId,
    session: SessionId,
    caller: String,
    state: TaskState,
    result: Option<String>,
}

#[derive(Debug, Default)]
pub struct TaskRegistry {
    tasks: HashMap<TaskId, TaskRecord>,
}

impl TaskRegistry {
    pub fn register(
        &mut self,
        task_id: TaskId,
        host: HostId,
        session: SessionId,
        caller: impl Into<String>,
    ) -> Result<(), &'static str> {
        let caller = caller.into();
        if caller.trim().is_empty() {
            return Err("task caller must not be empty");
        }
        if self.tasks.contains_key(&task_id) {
            return Err("task id already exists");
        }
        self.tasks.insert(
            task_id,
            TaskRecord {
                host,
                session,
                caller,
                state: TaskState::Pending,
                result: None,
            },
        );
        Ok(())
    }

    pub fn transition(
        &mut self,
        task_id: &TaskId,
        caller: &str,
        next: TaskState,
        result: Option<String>,
    ) -> Result<(), &'static str> {
        let record = self.tasks.get_mut(task_id).ok_or("unknown task id")?;
        if record.caller != caller {
            return Err("only the owning caller may transition a task");
        }
        if record.state.is_terminal() {
            return Err("task is already terminal");
        }
        record.state = next;
        record.result = result;
        Ok(())
    }

    pub fn owned_by(
        &self,
        task_id: &TaskId,
        host: &HostId,
        session: &SessionId,
        caller: &str,
    ) -> bool {
        self.tasks.get(task_id).is_some_and(|record| {
            &record.host == host && &record.session == session && record.caller == caller
        })
    }

    pub fn state(&self, task_id: &TaskId) -> Option<TaskState> {
        self.tasks.get(task_id).map(|record| record.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> (TaskId, HostId, SessionId) {
        (
            TaskId::new("task-1").expect("valid task"),
            HostId::new("host-1").expect("valid host"),
            SessionId::new("session-1").expect("valid session"),
        )
    }

    fn registry() -> TaskRegistry {
        let (task, host, session) = ids();
        let mut registry = TaskRegistry::default();
        registry
            .register(task, host, session, "gui")
            .expect("valid task");
        registry
    }

    #[test]
    fn rejects_duplicate_task_ids() {
        let (task, host, session) = ids();
        let mut registry = registry();
        assert!(registry.register(task, host, session, "gui").is_err());
    }

    #[test]
    fn only_owner_can_transition() {
        let (task, _, _) = ids();
        let mut registry = registry();
        assert!(registry
            .transition(&task, "mcp", TaskState::Running, None)
            .is_err());
        assert!(registry
            .transition(&task, "gui", TaskState::Running, None)
            .is_ok());
        assert_eq!(registry.state(&task), Some(TaskState::Running));
    }

    #[test]
    fn terminal_task_cannot_change() {
        let (task, _, _) = ids();
        let mut registry = registry();
        registry
            .transition(&task, "gui", TaskState::Succeeded, Some("done".to_string()))
            .expect("complete");
        assert!(registry
            .transition(&task, "gui", TaskState::Cancelled, None)
            .is_err());
    }

    #[test]
    fn ownership_checks_host_session_and_caller() {
        let (task, host, session) = ids();
        let registry = registry();
        assert!(registry.owned_by(&task, &host, &session, "gui"));
        assert!(!registry.owned_by(&task, &host, &session, "mcp"));
    }
}
