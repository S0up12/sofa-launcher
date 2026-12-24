//! The keyboard's window in another process, above the Start menu and Search.
//!
//! Windows keeps those above every normal window. A process with UIAccess is above them, and
//! only the logon service can start one: `sofa-logon keyboard`, as the signed-in user. It
//! draws the keyboard and says what was pressed; the agent does the typing and keeps its own
//! window for when there is no helper.
//!
//! The helper connects to the agent's pipe ([`pipe_name`]) and both send JSON lines
//! ([`Command`] and [`Report`]).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sofa_core::ipc::{self, LineSplitter};
use sofa_core::settings::PadStyle;
use sofa_core::winsec::{self, PipeSecurity};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{sleep, timeout};

use crate::state::KeyOut;
use crate::{OskError, OskHandle, OskInput, Window};

/// Between attempts to connect to the agent, or to create its pipe.
const RETRY: Duration = Duration::from_secs(2);
/// The other side does not read for this long: it hangs.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest line; a message is far shorter.
const MAX_LINE: usize = 4096;

/// To the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Command {
    /// With the text field (top, bottom) to stay clear of.
    Show(Option<(i32, i32)>),
    Hide,
    Toggle,
    Input(OskInput),
    Pad(PadStyle),
    Dutch(bool),
}

/// From the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Report {
    Visible(bool),
    Type(Vec<KeyOut>),
}

/// This session's pipe between the agent and the helper.
fn pipe_name() -> String {
    format!("{}-keyboard", ipc::pipe_name())
}

/// Sends what `out` gives as lines and hands each line that comes in to `on_message`, until
/// either side is gone.
async fn exchange<S, R>(
    stream: S,
    out: &mut UnboundedReceiver<impl Serialize>,
    mut on_message: impl FnMut(R),
) where
    S: AsyncRead + AsyncWrite,
    R: for<'a> Deserialize<'a>,
{
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut lines = LineSplitter::new(MAX_LINE);
    let mut chunk = [0u8; 1024];
    loop {
        tokio::select! {
            // `read` is cancel-safe.
            read = reader.read(&mut chunk) => {
                let Ok(n @ 1..) = read else { return };
                let Ok(lines) = lines.push(&chunk[..n]) else { return };
                for line in lines {
                    match ipc::decode(&line) {
                        Ok(message) => on_message(message),
                        Err(e) => tracing::warn!("osk: bad message: {e}"),
                    }
                }
            }
            message = out.recv() => {
                let Some(Ok(line)) = message.map(|m| ipc::encode(&m)) else { return };
                let written = timeout(WRITE_TIMEOUT, writer.write_all(line.as_bytes())).await;
                if !matches!(written, Ok(Ok(()))) {
                    return;
                }
            }
        }
    }
}

/// One pipe instance only this user (and SYSTEM) can open. See the agent's `pipe.rs` for why
/// only the first may ask to be the first.
fn create(name: &str, first: bool) -> std::io::Result<NamedPipeServer> {
    let mut security = PipeSecurity::current_user()?;
    // SAFETY: the attributes live through the call, which copies them.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, security.as_mut_ptr())
    }
}

impl OskHandle {
    /// Agent side: use the helper's window whenever one is connected. Runs forever.
    pub async fn serve_helper(self) {
        self.serve(&pipe_name(), |keys| {
            crate::typing::send(keys);
        })
        .await;
    }

    async fn serve(self, name: &str, type_keys: impl Fn(&[KeyOut]) + Send + Sync) {
        let mut owned = false;
        loop {
            let server = match create(name, !owned) {
                Ok(server) => server,
                Err(e) => {
                    tracing::warn!("osk: no pipe for the helper: {e}");
                    sleep(RETRY).await;
                    continue;
                }
            };
            owned = true;
            if server.connect().await.is_err() {
                continue;
            }
            let (commands, mut out) = unbounded_channel();
            self.set_helper(Some(commands));
            tracing::info!("keyboard helper connected: the keyboard goes above the Start menu");
            exchange(server, &mut out, |report| match report {
                Report::Visible(visible) => self.helper_visible(visible),
                Report::Type(keys) => type_keys(&keys),
            })
            .await;
            self.set_helper(None);
            tracing::info!("keyboard helper gone: using the agent's own window");
        }
    }
}

/// Helper side: show the keyboard for the agent of this session. Runs until the window cannot
/// be made; without an agent it only looks for one now and then.
pub fn run_helper() -> Result<(), OskError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let name = pipe_name();
    runtime.block_on(async {
        loop {
            if let Some(pipe) = connect(&name) {
                let (reports, mut out) = unbounded_channel();
                let typed = reports.clone();
                let window = Window::open(
                    move |visible| {
                        let _ = reports.send(Report::Visible(visible));
                    },
                    move |keys| {
                        let _ = typed.send(Report::Type(keys.to_vec()));
                    },
                )?;
                exchange(pipe, &mut out, |command| window.send(command)).await;
            }
            sleep(RETRY).await;
        }
    })
}

/// The agent's pipe, if it is there and really this user's. (tokio lets the server see who
/// connects, but not act as them.)
fn connect(name: &str) -> Option<tokio::net::windows::named_pipe::NamedPipeClient> {
    use std::os::windows::io::AsRawHandle;
    let pipe = ClientOptions::new().open(name).ok()?;
    let handle = windows::Win32::Foundation::HANDLE(pipe.as_raw_handle());
    let server = winsec::pipe_server_pid(handle).ok()?;
    winsec::is_same_user(server).ok()?.then_some(pipe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};
    use tokio::io::BufReader;
    use tokio::io::{AsyncBufReadExt, Lines, ReadHalf, WriteHalf};
    use tokio::net::windows::named_pipe::NamedPipeClient;

    type Helper = (
        Lines<BufReader<ReadHalf<NamedPipeClient>>>,
        WriteHalf<NamedPipeClient>,
    );

    async fn helper(name: &str) -> Helper {
        for _ in 0..200 {
            if let Some(pipe) = connect(name) {
                let (r, w) = tokio::io::split(pipe);
                return (BufReader::new(r).lines(), w);
            }
            sleep(Duration::from_millis(10)).await;
        }
        panic!("no pipe");
    }

    async fn say(helper: &mut Helper, report: Report) {
        let line = ipc::encode(&report).unwrap();
        helper.1.write_all(line.as_bytes()).await.unwrap();
    }

    async fn heard<T: std::fmt::Debug>(rx: &Receiver<T>) -> T {
        for _ in 0..200 {
            if let Ok(v) = rx.try_recv() {
                return v;
            }
            sleep(Duration::from_millis(10)).await;
        }
        panic!("nothing heard");
    }

    #[tokio::test]
    async fn a_connected_helper_shows_and_the_agent_types() {
        let name = format!(r"\\.\pipe\sofa-osk-test-{}", std::process::id());
        let (seen, visible) = channel();
        let (typed, keys) = channel();
        let osk = crate::spawn(move |v| seen.send(v).unwrap_or_default()).unwrap();
        let (server, server_name) = (osk.clone(), name.clone());
        tokio::spawn(async move {
            let type_keys = move |k: &[KeyOut]| typed.send(k.to_vec()).unwrap();
            server.serve(&server_name, type_keys).await;
        });

        // The second round: a helper that went away can come back.
        for _ in 0..2 {
            let mut helper = helper(&name).await;
            // Until the agent has seen it, commands go to its own window (hidden: no effect).
            while !osk.has_helper() {
                sleep(Duration::from_millis(5)).await;
            }
            osk.show_clear_of(5, 9);
            let line = helper.0.next_line().await.unwrap().unwrap();
            let command: Command = ipc::decode(&line).unwrap();
            assert_eq!(command, Command::Show(Some((5, 9))));

            say(&mut helper, Report::Visible(true)).await;
            assert!(heard(&visible).await);
            let pressed = vec![KeyOut::Text('é'), KeyOut::Vk(13)];
            say(&mut helper, Report::Type(pressed.clone())).await;
            assert_eq!(heard(&keys).await, pressed);

            // Gone with the keyboard up (the PC was locked): the agent must not think it is
            // still there, or the controller would keep steering it.
            drop(helper);
            assert!(!heard(&visible).await);
            assert!(!osk.has_helper());
        }
    }
}
