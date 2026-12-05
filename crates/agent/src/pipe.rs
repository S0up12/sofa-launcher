//! Named-pipe server the shell connects to: newline-delimited JSON (`sofa_core::ipc`).
//!
//! One client at a time: the next pipe instance is created only after the current client
//! disconnects. The very first instance is created with `first_pipe_instance` so the agent
//! fails (and retries) rather than share a name another process squats. Later instances
//! must not use it: tokio/mio closes a dropped instance asynchronously (pending overlapped
//! I/O), so an immediate re-create with `first_pipe_instance` fails with access denied.
//! Messages sent while no shell is connected are dropped (they would be stale by the time
//! a shell connects). A shell that sends a line over [`ipc::MAX_LINE`] or stops reading
//! for [`WRITE_TIMEOUT`] is disconnected.
//!
//! Access: the pipe name is per session ([`ipc::pipe_name`]), remote clients are rejected,
//! and every instance gets a protected DACL that admits only the current user and SYSTEM
//! ([`PipeSecurity::current_user`]), so other users on the machine cannot connect.

use std::time::Duration;

use sofa_core::ipc::{self, LineSplitter, ToAgent, ToShell};
use sofa_core::winsec::PipeSecurity;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::mpsc;

use crate::events::{AgentEvent, EventSender, ShellEvent};

/// Delay before retrying when the pipe cannot be created.
const RETRY: Duration = Duration::from_secs(1);
/// A shell that does not take a message within this long is hung: drop it.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// Read buffer size; lines are capped separately at [`ipc::MAX_LINE`].
const READ_CHUNK: usize = 8 * 1024;

/// Sends messages to the connected shell. Cheap to clone; usable from any thread.
#[derive(Debug, Clone)]
pub struct PipeHandle {
    tx: mpsc::UnboundedSender<ToShell>,
}

impl PipeHandle {
    /// Queue `msg` for the shell. Dropped if no shell is connected or the server stopped.
    pub fn send(&self, msg: ToShell) {
        if self.tx.send(msg).is_err() {
            tracing::warn!("pipe server is gone; message dropped");
        }
    }
}

/// The pipe server task.
pub struct PipeServer;

impl PipeServer {
    /// Serve [`ipc::pipe_name`]. Must be called inside a tokio runtime.
    pub fn spawn(events: EventSender) -> PipeHandle {
        Self::spawn_named(ipc::pipe_name(), events)
    }

    /// Serve the pipe `name` (tests use a unique name). Must be called inside a tokio runtime.
    /// The task ends when every [`PipeHandle`] is dropped or the event receiver is gone.
    pub fn spawn_named(name: String, events: EventSender) -> PipeHandle {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(run(name, events, rx));
        PipeHandle { tx }
    }
}

/// One pipe instance with the current-user-only DACL.
fn create(name: &str, first: bool) -> std::io::Result<NamedPipeServer> {
    let mut security = PipeSecurity::current_user()?;
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    // SAFETY: the attributes (and their descriptor) live until `security` drops after the
    // call; CreateNamedPipeW copies the descriptor.
    unsafe { options.create_with_security_attributes_raw(name, security.as_mut_ptr()) }
}

/// Why serving a client ended.
enum Served {
    /// Client disconnected; accept the next one.
    Disconnected,
    /// All handles dropped or the dispatcher is gone; stop.
    Shutdown,
}

async fn run(name: String, events: EventSender, mut out: mpsc::UnboundedReceiver<ToShell>) {
    let mut owned = false;
    loop {
        let server = match create(&name, !owned) {
            Ok(server) => {
                owned = true;
                server
            }
            Err(e) => {
                tracing::error!("cannot create pipe {name}: {e}; retrying");
                tokio::time::sleep(RETRY).await;
                continue;
            }
        };

        // Wait for a client, discarding anything sent meanwhile.
        let connected = loop {
            tokio::select! {
                result = server.connect() => break result,
                msg = out.recv() => match msg {
                    Some(msg) => tracing::debug!(?msg, "no shell connected; dropped"),
                    None => return,
                },
            }
        };
        if let Err(e) = connected {
            tracing::warn!("pipe connect failed: {e}");
            continue;
        }

        tracing::info!("shell connected");
        if events
            .send(AgentEvent::Shell(ShellEvent::Connected))
            .is_err()
        {
            return;
        }
        let served = serve(server, &events, &mut out).await;
        tracing::info!("shell disconnected");
        if events
            .send(AgentEvent::Shell(ShellEvent::Disconnected))
            .is_err()
        {
            return;
        }
        if let Served::Shutdown = served {
            return;
        }
    }
}

async fn serve(
    server: NamedPipeServer,
    events: &EventSender,
    out: &mut mpsc::UnboundedReceiver<ToShell>,
) -> Served {
    let (mut reader, mut writer) = tokio::io::split(server);
    let mut splitter = LineSplitter::default();
    let mut chunk = vec![0u8; READ_CHUNK];
    loop {
        tokio::select! {
            // `read` is cancel-safe: nothing is lost when the other branch wins.
            read = reader.read(&mut chunk) => {
                let n = match read {
                    Ok(0) => return Served::Disconnected,
                    Ok(n) => n,
                    Err(e) => {
                        tracing::debug!("pipe read: {e}");
                        return Served::Disconnected;
                    }
                };
                let lines = match splitter.push(&chunk[..n]) {
                    Ok(lines) => lines,
                    Err(e) => {
                        tracing::warn!("dropping shell connection: {e}");
                        return Served::Disconnected;
                    }
                };
                for line in lines.iter().filter(|l| !l.trim().is_empty()) {
                    match ipc::decode::<ToAgent>(line) {
                        Ok(msg) => {
                            tracing::debug!(?msg, "from shell");
                            if events.send(AgentEvent::Shell(ShellEvent::Message(msg))).is_err() {
                                return Served::Shutdown;
                            }
                        }
                        Err(e) => tracing::warn!("bad message from shell ({e}): {line}"),
                    }
                }
            },
            msg = out.recv() => {
                let Some(msg) = msg else { return Served::Shutdown };
                let line = match ipc::encode(&msg) {
                    Ok(line) => line,
                    Err(e) => {
                        tracing::error!("cannot encode {msg:?}: {e}");
                        continue;
                    }
                };
                match tokio::time::timeout(WRITE_TIMEOUT, writer.write_all(line.as_bytes())).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        tracing::debug!("pipe write: {e}");
                        return Served::Disconnected;
                    }
                    Err(_) => {
                        tracing::warn!("shell not reading for {WRITE_TIMEOUT:?}; dropping it");
                        return Served::Disconnected;
                    }
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events;
    use sofa_core::ipc::Nav;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
    use tokio::time::timeout;

    const WAIT: Duration = Duration::from_secs(5);

    /// Unique per test: tests run in parallel and the clock alone can collide.
    fn unique_name() -> String {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!(r"\\.\pipe\sofa-test-{}-{n}-{nanos}", std::process::id())
    }

    async fn connect(name: &str) -> NamedPipeClient {
        timeout(WAIT, async {
            loop {
                match ClientOptions::new().open(name) {
                    Ok(client) => return client,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        })
        .await
        .expect("pipe server never appeared")
    }

    async fn next(rx: &mut events::EventReceiver) -> AgentEvent {
        timeout(WAIT, rx.recv()).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn round_trip_and_reconnect() {
        let name = unique_name();
        let (tx, mut rx) = events::channel();
        let handle = PipeServer::spawn_named(name.clone(), tx);

        for round in 0..2 {
            let client = connect(&name).await;
            assert_eq!(
                next(&mut rx).await,
                AgentEvent::Shell(ShellEvent::Connected)
            );

            let (reader, mut writer) = tokio::io::split(client);
            let hello = ToAgent::Hello {
                version: format!("test-{round}"),
                pid: 1234,
            };
            writer
                .write_all(ipc::encode(&hello).unwrap().as_bytes())
                .await
                .unwrap();
            writer.write_all(b"not json\n").await.unwrap();
            let launch = ToAgent::Launch {
                game_id: "steam:1".into(),
            };
            writer
                .write_all(ipc::encode(&launch).unwrap().as_bytes())
                .await
                .unwrap();
            assert_eq!(
                next(&mut rx).await,
                AgentEvent::Shell(ShellEvent::Message(hello))
            );
            // The bad line is skipped, not fatal.
            assert_eq!(
                next(&mut rx).await,
                AgentEvent::Shell(ShellEvent::Message(launch))
            );

            handle.send(ToShell::Nav { nav: Nav::Down });
            handle.send(ToShell::Show);
            let mut lines = BufReader::new(reader).lines();
            let line = timeout(WAIT, lines.next_line())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(
                ipc::decode::<ToShell>(&line).unwrap(),
                ToShell::Nav { nav: Nav::Down }
            );
            let line = timeout(WAIT, lines.next_line())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(ipc::decode::<ToShell>(&line).unwrap(), ToShell::Show);

            drop(lines);
            drop(writer);
            assert_eq!(
                next(&mut rx).await,
                AgentEvent::Shell(ShellEvent::Disconnected)
            );
        }
    }

    #[tokio::test]
    async fn pipe_admits_only_this_user_and_system() {
        use sofa_core::winsec;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;

        let name = unique_name();
        let (tx, mut rx) = events::channel();
        let _handle = PipeServer::spawn_named(name.clone(), tx);
        let client = connect(&name).await;
        assert_eq!(
            next(&mut rx).await,
            AgentEvent::Shell(ShellEvent::Connected)
        );
        let raw = HANDLE(client.as_raw_handle());
        // What the shell checks before trusting the server.
        let pid = winsec::pipe_server_pid(raw).unwrap();
        assert_eq!(pid, std::process::id());
        assert!(winsec::is_same_user(pid).unwrap());
        // Protected DACL with exactly two allow entries: SYSTEM and this user.
        let sddl = winsec::dacl_sddl(raw).unwrap();
        let sid = winsec::current_user_sid().unwrap();
        assert!(sddl.starts_with("D:P"), "{sddl}");
        assert_eq!(sddl.matches("(A;").count(), 2, "{sddl}");
        assert!(sddl.contains(";;;SY)"), "{sddl}");
        // The built-in Administrator (RID 500, as on CI runners) is written as the alias LA.
        let alias = sid.ends_with("-500").then_some("LA");
        assert!(
            sddl.contains(&format!(";;;{sid})"))
                || alias.is_some_and(|a| sddl.contains(&format!(";;;{a})"))),
            "{sddl}"
        );
    }

    #[tokio::test]
    async fn oversized_line_drops_the_client() {
        let name = unique_name();
        let (tx, mut rx) = events::channel();
        let _handle = PipeServer::spawn_named(name.clone(), tx);
        let client = connect(&name).await;
        assert_eq!(
            next(&mut rx).await,
            AgentEvent::Shell(ShellEvent::Connected)
        );
        let (_reader, mut writer) = tokio::io::split(client);
        // No newline, one byte over the cap. The write may fail once the server hangs up.
        tokio::spawn(async move {
            let _ = writer.write_all(&vec![b'a'; ipc::MAX_LINE + 1]).await;
            // Keep the pipe open so only the cap can end the connection.
            tokio::time::sleep(WAIT * 2).await;
        });
        assert_eq!(
            next(&mut rx).await,
            AgentEvent::Shell(ShellEvent::Disconnected)
        );
    }

    #[tokio::test]
    async fn client_that_stops_reading_is_dropped() {
        let name = unique_name();
        let (tx, mut rx) = events::channel();
        let handle = PipeServer::spawn_named(name.clone(), tx);
        let client = connect(&name).await;
        assert_eq!(
            next(&mut rx).await,
            AgentEvent::Shell(ShellEvent::Connected)
        );
        // Far more than the pipe buffer holds; the client never reads.
        for _ in 0..50_000 {
            handle.send(ToShell::Nav { nav: Nav::Down });
        }
        assert_eq!(
            next(&mut rx).await,
            AgentEvent::Shell(ShellEvent::Disconnected)
        );
        drop(client);
    }

    #[tokio::test]
    async fn messages_without_client_are_dropped() {
        let name = unique_name();
        let (tx, mut rx) = events::channel();
        let handle = PipeServer::spawn_named(name.clone(), tx);
        handle.send(ToShell::Hide);
        // Give the server a moment to discard it.
        tokio::time::sleep(Duration::from_millis(100)).await;

        let client = connect(&name).await;
        assert_eq!(
            next(&mut rx).await,
            AgentEvent::Shell(ShellEvent::Connected)
        );
        handle.send(ToShell::Show);
        let mut lines = BufReader::new(client).lines();
        let line = timeout(WAIT, lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ipc::decode::<ToShell>(&line).unwrap(), ToShell::Show);
    }
}
