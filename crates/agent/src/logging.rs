//! Tracing setup: daily rolling file in `%APPDATA%\sofa\logs`, plus stderr in debug builds.
//!
//! Level comes from `RUST_LOG` if set, else `info` (`debug` for sofa crates in debug builds).

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, fmt};

/// Log files kept before the oldest is deleted.
const MAX_LOG_FILES: usize = 7;

/// Keeps the background log writer alive; flushes on drop. Hold it until `main` returns.
#[must_use = "dropping the guard stops file logging"]
pub struct LogGuard {
    _worker: Option<WorkerGuard>,
}

/// Install the global subscriber. Files go to `log_dir/agent.<date>.log`.
/// If `log_dir` is `None` or cannot be created, only stderr (debug builds) is used.
pub fn init(log_dir: Option<&Path>) -> LogGuard {
    let default = if cfg!(debug_assertions) {
        "info,sofa_agent=debug,sofa_input=debug,sofa_osk=debug,sofa_tv=debug"
    } else {
        "info"
    };
    let filter = || EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default));

    let mut file_error = None;
    let (file_layer, guard) = match log_dir.map(appender) {
        Some(Ok(appender)) => {
            let (writer, guard) = tracing_appender::non_blocking(appender);
            let layer = fmt::layer()
                .with_writer(writer)
                .with_ansi(false)
                .with_filter(filter());
            (Some(layer), Some(guard))
        }
        Some(Err(e)) => {
            file_error = Some(e);
            (None, None)
        }
        None => (None, None),
    };
    let stderr_layer = cfg!(debug_assertions).then(|| {
        fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(filter())
    });

    // A second init (e.g. in tests) is harmless; ignore the error.
    let _ = tracing_subscriber::registry()
        .with(file_layer)
        .with(stderr_layer)
        .try_init();

    if let Some(e) = file_error {
        tracing::warn!("file logging disabled: {e}");
    }
    LogGuard { _worker: guard }
}

fn appender(dir: &Path) -> anyhow::Result<RollingFileAppender> {
    std::fs::create_dir_all(dir)?;
    Ok(RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("agent")
        .filename_suffix("log")
        .max_log_files(MAX_LOG_FILES)
        .build(dir)?)
}
