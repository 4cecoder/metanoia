//! Python-style stdout capture: each `print(...)` in the oracle becomes one line.

/// Ordered log lines of a tool run. [`Log::stdout`] renders them exactly as
/// the Python `print` calls would have written them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Log {
    lines: Vec<String>,
}

impl Log {
    pub fn push(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Joined with `\n` and terminated with a final newline, like `print`.
    pub fn stdout(&self) -> String {
        let mut out = self.lines.join("\n");
        out.push('\n');
        out
    }
}
