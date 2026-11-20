#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectKind {
    Gradle,
    Xcode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildTask {
    AssembleDebug,
    InstallDebug,
    XcodeBuild,
    Test,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRef {
    kind: ProjectKind,
    path: String,
    trusted: bool,
}

impl ProjectRef {
    pub fn new(
        kind: ProjectKind,
        path: impl Into<String>,
        trusted: bool,
    ) -> Result<Self, &'static str> {
        let path = path.into();
        if path.trim().is_empty() {
            return Err("project path must not be empty");
        }
        Ok(Self {
            kind,
            path,
            trusted,
        })
    }

    pub fn kind(&self) -> ProjectKind {
        self.kind
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn build_tasks(&self) -> Result<Vec<BuildTask>, &'static str> {
        if !self.trusted {
            return Err("project is not trusted");
        }
        Ok(match self.kind {
            ProjectKind::Gradle => vec![BuildTask::AssembleDebug, BuildTask::InstallDebug],
            ProjectKind::Xcode => vec![BuildTask::XcodeBuild, BuildTask::Test],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_path() {
        assert!(ProjectRef::new(ProjectKind::Gradle, " ", true).is_err());
    }

    #[test]
    fn untrusted_project_has_no_build_tasks() {
        let project =
            ProjectRef::new(ProjectKind::Gradle, "/repo/app", false).expect("valid project");
        assert!(project.build_tasks().is_err());
    }

    #[test]
    fn trusted_project_returns_kind_specific_tasks() {
        let gradle =
            ProjectRef::new(ProjectKind::Gradle, "/repo/app", true).expect("valid project");
        assert_eq!(
            gradle.build_tasks().expect("trusted"),
            vec![BuildTask::AssembleDebug, BuildTask::InstallDebug]
        );

        let xcode = ProjectRef::new(ProjectKind::Xcode, "/repo/App.xcodeproj", true)
            .expect("valid project");
        assert_eq!(
            xcode.build_tasks().expect("trusted"),
            vec![BuildTask::XcodeBuild, BuildTask::Test]
        );
    }
}
