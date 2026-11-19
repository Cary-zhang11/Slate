#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimulatorState {
    Unknown,
    MissingRuntime,
    Shutdown,
    Booting,
    Booted,
}

impl SimulatorState {
    pub fn can_deploy(&self) -> bool {
        matches!(self, Self::Booted)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Unknown => "未验证",
            Self::MissingRuntime => "缺少 runtime",
            Self::Shutdown => "已关闭",
            Self::Booting => "启动中",
            Self::Booted => "已启动",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_booted_simulator_can_deploy() {
        assert!(!SimulatorState::Unknown.can_deploy());
        assert!(!SimulatorState::Booting.can_deploy());
        assert!(SimulatorState::Booted.can_deploy());
    }

    #[test]
    fn labels_are_stable() {
        assert_eq!(SimulatorState::MissingRuntime.label(), "缺少 runtime");
        assert_eq!(SimulatorState::Booted.label(), "已启动");
    }
}
