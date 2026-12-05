//! Start, stop and watch the sofa-shell process.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use anyhow::{Context, bail};

/// Shell executable file name, expected next to sofa-agent.exe by default.
pub const SHELL_EXE: &str = "sofa-shell.exe";

/// Where the shell lives: the `settings.shell.exe` override, else next to `agent_exe`.
pub fn resolve_exe(setting: Option<&str>, agent_exe: &Path) -> PathBuf {
    match setting.map(str::trim).filter(|s| !s.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => agent_exe
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(SHELL_EXE),
    }
}

/// The shell process this agent started (if any).
#[derive(Debug)]
pub struct ShellProc {
    exe: PathBuf,
    child: Option<Child>,
}

impl ShellProc {
    /// Track the shell at `exe` (nothing is started yet).
    pub fn new(exe: PathBuf) -> Self {
        Self { exe, child: None }
    }

    /// Build from the settings override and the current executable's location.
    pub fn from_settings(setting: Option<&str>) -> anyhow::Result<Self> {
        let agent = std::env::current_exe().context("current_exe")?;
        Ok(Self::new(resolve_exe(setting, &agent)))
    }

    /// Process id of the shell this agent started, if any.
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Whether the shell this agent started is still alive. A shell started some other way
    /// (e.g. `npm run tauri dev`) is not seen here; the pipe connection covers that case.
    pub fn is_running(&mut self) -> bool {
        match &mut self.child {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                Ok(Some(status)) => {
                    tracing::info!("shell exited: {status}");
                    self.child = None;
                    false
                }
                Err(e) => {
                    tracing::warn!("shell status unknown: {e}");
                    self.child = None;
                    false
                }
            },
            None => false,
        }
    }

    /// Start the shell unless it already runs. `hidden`: it waits for a Show.
    pub fn start(&mut self, hidden: bool) -> anyhow::Result<()> {
        if self.is_running() {
            return Ok(());
        }
        if !self.exe.is_file() {
            bail!("shell not found at {}", self.exe.display());
        }
        let mut command = Command::new(&self.exe);
        // Tells the shell it was started by the agent, not from a shortcut.
        command.env(sofa_core::ipc::FROM_AGENT_ENV, "1");
        if hidden {
            command.env(sofa_core::ipc::START_HIDDEN_ENV, "1");
        }
        if let Some(dir) = self.exe.parent() {
            command.current_dir(dir);
        }
        let child = command
            .spawn()
            .with_context(|| format!("starting {}", self.exe.display()))?;
        tracing::info!(pid = child.id(), "shell started: {}", self.exe.display());
        self.child = Some(child);
        Ok(())
    }

    /// Kill the shell if this agent started it and it is still running.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            match child.try_wait() {
                Ok(Some(_)) => {}
                _ => {
                    if let Err(e) = child.kill() {
                        tracing::warn!("killing shell: {e}");
                    }
                    let _ = child.wait();
                    tracing::info!("shell stopped");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_next_to_agent() {
        let agent = Path::new(r"C:\sofa\sofa-agent.exe");
        assert_eq!(
            resolve_exe(None, agent),
            PathBuf::from(r"C:\sofa\sofa-shell.exe")
        );
        assert_eq!(
            resolve_exe(Some("  "), agent),
            PathBuf::from(r"C:\sofa\sofa-shell.exe")
        );
    }

    #[test]
    fn setting_overrides() {
        let agent = Path::new(r"C:\sofa\sofa-agent.exe");
        assert_eq!(
            resolve_exe(Some(r"D:\dev\shell.exe"), agent),
            PathBuf::from(r"D:\dev\shell.exe")
        );
    }

    #[test]
    fn missing_exe_is_an_error_and_not_running() {
        let mut shell = ShellProc::new(PathBuf::from(r"C:\definitely\not\here\sofa-shell.exe"));
        assert!(shell.start(false).is_err());
        assert!(!shell.is_running());
        shell.stop();
    }
}
