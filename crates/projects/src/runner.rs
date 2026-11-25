use std::collections::VecDeque;

use crate::build_plan::ArtifactDescriptor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildPhase {
    Queued,
    Running,
    BuildSucceeded,
    BuildFailed,
    InstallFailed,
    Completed,
    Cancelled,
}

impl BuildPhase {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::BuildFailed | Self::InstallFailed | Self::Completed | Self::Cancelled
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRun {
    phase: BuildPhase,
    artifact: Option<ArtifactDescriptor>,
}

impl BuildRun {
    pub fn new() -> Self {
        Self {
            phase: BuildPhase::Queued,
            artifact: None,
        }
    }

    pub fn start(&mut self) -> Result<(), &'static str> {
        if self.phase != BuildPhase::Queued {
            return Err("build run is not queued");
        }
        self.phase = BuildPhase::Running;
        Ok(())
    }

    pub fn complete_build(&mut self, artifact: ArtifactDescriptor) -> Result<(), &'static str> {
        if self.phase != BuildPhase::Running {
            return Err("build run is not running");
        }
        self.artifact = Some(artifact);
        self.phase = BuildPhase::BuildSucceeded;
        Ok(())
    }

    pub fn mark_installed(&mut self) -> Result<(), &'static str> {
        if self.phase != BuildPhase::BuildSucceeded || self.artifact.is_none() {
            return Err("install needs a completed build artifact");
        }
        self.phase = BuildPhase::Completed;
        Ok(())
    }

    pub fn mark_install_failed(&mut self) -> Result<(), &'static str> {
        if self.phase != BuildPhase::BuildSucceeded || self.artifact.is_none() {
            return Err("install failure needs a completed build artifact");
        }
        self.phase = BuildPhase::InstallFailed;
        Ok(())
    }

    pub fn phase(&self) -> BuildPhase {
        self.phase
    }

    pub fn artifact(&self) -> Option<&ArtifactDescriptor> {
        self.artifact.as_ref()
    }
}

#[derive(Debug)]
pub struct BoundedBuildLog {
    lines: VecDeque<String>,
    capacity: usize,
    dropped: u64,
}

impl BoundedBuildLog {
    pub fn new(capacity: usize) -> Result<Self, &'static str> {
        if capacity == 0 {
            return Err("build log capacity must be positive");
        }
        Ok(Self {
            lines: VecDeque::with_capacity(capacity),
            capacity,
            dropped: 0,
        })
    }

    pub fn push(&mut self, line: impl Into<String>) {
        if self.lines.len() == self.capacity {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.push_back(line.into());
    }

    /// Read-only view of retained lines, oldest first.
    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(String::as_str)
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_plan::ArtifactKind;

    fn artifact() -> ArtifactDescriptor {
        ArtifactDescriptor::new(
            ArtifactKind::Apk,
            "app/build/outputs/apk/debug/app-debug.apk",
        )
        .expect("valid artifact")
    }

    #[test]
    fn cannot_complete_build_before_start() {
        let mut run = BuildRun::new();
        assert!(run.complete_build(artifact()).is_err());
        assert_eq!(run.phase(), BuildPhase::Queued);
    }

    #[test]
    fn install_requires_completed_build() {
        let mut run = BuildRun::new();
        run.start().expect("start");
        assert!(run.mark_installed().is_err());
        run.complete_build(artifact()).expect("build");
        run.mark_installed().expect("install");
        assert_eq!(run.phase(), BuildPhase::Completed);
    }

    #[test]
    fn install_failure_is_not_full_success() {
        let mut run = BuildRun::new();
        run.start().expect("start");
        run.complete_build(artifact()).expect("build");
        run.mark_install_failed().expect("install failure");
        assert_eq!(run.phase(), BuildPhase::InstallFailed);
        assert!(run.phase().is_terminal());
    }

    #[test]
    fn build_log_is_bounded() {
        let mut log = BoundedBuildLog::new(1).expect("valid log");
        log.push("first");
        log.push("second");
        assert_eq!(log.dropped(), 1);
    }
}
