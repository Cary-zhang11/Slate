use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationState {
    Pending,
    Running,
    Cancelled,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OperationRecord {
    holder: String,
    state: OperationState,
}

#[derive(Debug, Default)]
pub struct OperationLedger {
    records: HashMap<String, OperationRecord>,
}

impl OperationLedger {
    pub fn begin(
        &mut self,
        operation_id: impl Into<String>,
        holder: impl Into<String>,
    ) -> Result<(), &'static str> {
        let operation_id = operation_id.into();
        let holder = holder.into();
        if operation_id.trim().is_empty() {
            return Err("operation id must not be empty");
        }
        if holder.trim().is_empty() {
            return Err("operation holder must not be empty");
        }
        if self.records.contains_key(&operation_id) {
            return Err("operation id already exists");
        }

        self.records.insert(
            operation_id,
            OperationRecord {
                holder,
                state: OperationState::Pending,
            },
        );
        Ok(())
    }

    pub fn mark_running(&mut self, operation_id: &str) -> Result<(), &'static str> {
        self.transition(operation_id, OperationState::Running, None)
    }

    pub fn complete(&mut self, operation_id: &str) -> Result<(), &'static str> {
        self.transition(operation_id, OperationState::Completed, None)
    }

    pub fn cancel(&mut self, operation_id: &str, holder: &str) -> Result<bool, &'static str> {
        match self.records.get(operation_id) {
            None => Ok(false),
            Some(record) if record.holder != holder => Err("only the owning holder may cancel"),
            Some(record)
                if matches!(
                    record.state,
                    OperationState::Cancelled | OperationState::Completed
                ) =>
            {
                Ok(false)
            }
            Some(_) => {
                self.transition(operation_id, OperationState::Cancelled, Some(holder))?;
                Ok(true)
            }
        }
    }

    pub fn state(&self, operation_id: &str) -> Option<OperationState> {
        self.records.get(operation_id).map(|record| record.state)
    }

    fn transition(
        &mut self,
        operation_id: &str,
        next: OperationState,
        holder: Option<&str>,
    ) -> Result<(), &'static str> {
        let record = self
            .records
            .get_mut(operation_id)
            .ok_or("unknown operation id")?;
        if let Some(holder) = holder {
            if record.holder != holder {
                return Err("only the owning holder may cancel");
            }
        }
        if matches!(
            record.state,
            OperationState::Cancelled | OperationState::Completed
        ) {
            return Err("operation is already terminal");
        }
        record.state = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_operation_ids() {
        let mut ledger = OperationLedger::default();
        ledger.begin("op-1", "gui").expect("first operation");
        assert!(ledger.begin("op-1", "mcp").is_err());
    }

    #[test]
    fn only_owner_can_cancel_pending_operation() {
        let mut ledger = OperationLedger::default();
        ledger.begin("op-1", "gui").expect("valid operation");

        assert!(ledger.cancel("op-1", "mcp").is_err());
        assert!(ledger.cancel("op-1", "gui").expect("owner cancel"));
        assert_eq!(ledger.state("op-1"), Some(OperationState::Cancelled));
    }

    #[test]
    fn completed_operation_cannot_be_cancelled() {
        let mut ledger = OperationLedger::default();
        ledger.begin("op-1", "gui").expect("valid operation");
        ledger.complete("op-1").expect("complete operation");

        assert!(!ledger
            .cancel("op-1", "gui")
            .expect("terminal cancel is a no-op"));
        assert_eq!(ledger.state("op-1"), Some(OperationState::Completed));
    }
}
