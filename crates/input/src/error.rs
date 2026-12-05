//! Errors returned by the public API.

/// Why the input engine could not start.
#[derive(Debug, thiserror::Error)]
pub enum InputError {
    #[error("SDL: {0}")]
    Sdl(String),
    #[error("could not start the input thread: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("the input thread exited during startup")]
    ThreadDied,
}
