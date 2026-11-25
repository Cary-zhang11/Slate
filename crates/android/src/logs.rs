use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashSource {
    AppException,
    NativeCrash,
    SystemCrash,
    ImportedReport,
}

impl CrashSource {
    pub fn label(self) -> &'static str {
        match self {
            CrashSource::AppException => "应用异常",
            CrashSource::NativeCrash => "原生崩溃",
            CrashSource::SystemCrash => "系统崩溃",
            CrashSource::ImportedReport => "导入报告",
        }
    }
}

pub fn classify_crash_line(line: &str) -> Option<CrashSource> {
    let lowered = line.to_ascii_lowercase();
    if lowered.contains("fatal exception") {
        return Some(CrashSource::AppException);
    }
    if lowered.contains("fatal signal") || lowered.contains("native crash") {
        return Some(CrashSource::NativeCrash);
    }
    if lowered.contains("system_server") && lowered.contains("fatal") {
        return Some(CrashSource::SystemCrash);
    }
    if lowered.contains("imported crash report") {
        return Some(CrashSource::ImportedReport);
    }
    None
}

#[derive(Debug)]
pub struct BoundedLogBuffer {
    lines: VecDeque<String>,
    capacity: usize,
    dropped: u64,
}

impl BoundedLogBuffer {
    pub fn new(capacity: usize) -> Result<Self, &'static str> {
        if capacity == 0 {
            return Err("log capacity must be positive");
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

    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(String::as_str)
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_app_exception_without_claiming_absence() {
        assert_eq!(
            classify_crash_line("E AndroidRuntime: FATAL EXCEPTION: main"),
            Some(CrashSource::AppException)
        );
        assert_eq!(classify_crash_line("normal log line"), None);
    }

    #[test]
    fn separates_native_and_system_crashes() {
        assert_eq!(
            classify_crash_line("Fatal signal 11 (SIGSEGV) in tid 1234"),
            Some(CrashSource::NativeCrash)
        );
        assert_eq!(
            classify_crash_line("system_server: FATAL EXCEPTION"),
            Some(CrashSource::AppException)
        );
        assert_eq!(
            classify_crash_line("system_server fatal watchdog"),
            Some(CrashSource::SystemCrash)
        );
    }

    #[test]
    fn buffer_is_bounded_and_reports_drops() {
        let mut buffer = BoundedLogBuffer::new(2).expect("valid buffer");
        buffer.push("a");
        buffer.push("b");
        buffer.push("c");
        assert_eq!(buffer.lines().collect::<Vec<_>>(), vec!["b", "c"]);
        assert_eq!(buffer.dropped(), 1);
    }

    #[test]
    fn rejects_zero_capacity() {
        assert!(BoundedLogBuffer::new(0).is_err());
    }
}
