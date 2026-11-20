use crate::project::{BuildTask, ProjectKind, ProjectRef};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactKind {
    Apk,
    SplitApk,
    Aab,
    Ipa,
    XcodeArchive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactDescriptor {
    kind: ArtifactKind,
    path: String,
}

impl ArtifactDescriptor {
    pub fn new(kind: ArtifactKind, path: impl Into<String>) -> Result<Self, &'static str> {
        let path = path.into();
        if path.trim().is_empty() {
            return Err("artifact path must not be empty");
        }
        Ok(Self { kind, path })
    }

    pub fn kind(&self) -> &ArtifactKind {
        &self.kind
    }

    pub fn path(&self) -> &str {
        &self.path
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPlan {
    kind: ProjectKind,
    task: BuildTask,
    target: String,
    artifact: ArtifactKind,
}

impl BuildPlan {
    pub fn new(
        project: &ProjectRef,
        task: BuildTask,
        target: impl Into<String>,
    ) -> Result<Self, &'static str> {
        let target = target.into();
        if target.trim().is_empty() {
            return Err("build target must not be empty");
        }

        let tasks = project.build_tasks()?;
        if !tasks.contains(&task) {
            return Err("task is not available for this project kind");
        }

        let artifact = match (project.kind(), &task) {
            (ProjectKind::Gradle, BuildTask::AssembleDebug) => ArtifactKind::Aab,
            (ProjectKind::Gradle, BuildTask::InstallDebug) => ArtifactKind::Apk,
            (ProjectKind::Xcode, BuildTask::XcodeBuild) => ArtifactKind::XcodeArchive,
            (ProjectKind::Xcode, BuildTask::Test) => ArtifactKind::Ipa,
            _ => return Err("unsupported build task mapping"),
        };

        Ok(Self {
            kind: project.kind(),
            task,
            target,
            artifact,
        })
    }

    pub fn kind(&self) -> ProjectKind {
        self.kind
    }

    pub fn task(&self) -> &BuildTask {
        &self.task
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn artifact(&self) -> &ArtifactKind {
        &self.artifact
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_project_has_no_build_plan() {
        let project =
            ProjectRef::new(ProjectKind::Gradle, "/repo/app", false).expect("valid project");
        assert!(BuildPlan::new(&project, BuildTask::AssembleDebug, "device-1").is_err());
    }

    #[test]
    fn gradle_install_plan_uses_apk_artifact() {
        let project =
            ProjectRef::new(ProjectKind::Gradle, "/repo/app", true).expect("valid project");
        let plan =
            BuildPlan::new(&project, BuildTask::InstallDebug, "device-1").expect("valid plan");
        assert_eq!(plan.artifact(), &ArtifactKind::Apk);
        assert_eq!(plan.target(), "device-1");
    }

    #[test]
    fn xcode_build_plan_uses_archive_artifact() {
        let project = ProjectRef::new(ProjectKind::Xcode, "/repo/App.xcodeproj", true)
            .expect("valid project");
        let plan = BuildPlan::new(&project, BuildTask::XcodeBuild, "iphone-1").expect("valid plan");
        assert_eq!(plan.artifact(), &ArtifactKind::XcodeArchive);
    }

    #[test]
    fn artifact_descriptor_rejects_empty_path() {
        assert!(ArtifactDescriptor::new(ArtifactKind::Apk, " ").is_err());
    }
}
