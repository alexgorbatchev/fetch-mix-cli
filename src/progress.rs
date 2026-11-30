use crate::{CancellationToken, Error, Result};
pub use cli_event_stream::{Reporter, Target};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::Path, sync::Arc, time::Duration};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    sync::{Mutex, mpsc},
    task::{JoinHandle, JoinSet},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Event {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub job_id: String,
    #[serde(default)]
    pub sequence: u64,
    #[serde(default)]
    pub timestamp: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phase: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_steps: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Value>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}
impl Event {
    pub fn stamped(mut self) -> Self {
        if self.timestamp.is_empty() {
            self.timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
        }
        self
    }
    pub fn new(kind: &str, phase: &str) -> Self {
        Self {
            kind: kind.into(),
            phase: phase.into(),
            ..Self::default()
        }
    }
    /// Whether this event ends the mix. Events forwarded from a track's
    /// downloader carry that track instead of a summary.
    fn finishes(&self) -> bool {
        self.track.is_none() && (self.kind == "error" || self.kind == "complete")
    }
}

const COMPLETE: f64 = 100.0;

#[derive(Default)]
struct JobState {
    sequence: u64,
    percent: f64,
    phase: String,
    finished: bool,
}

/// Numbers the events of one run and tracks its overall completion.
#[derive(Clone)]
pub struct JobReporter {
    inner: Reporter,
    job_id: Arc<str>,
    state: Arc<Mutex<JobState>>,
}
impl JobReporter {
    pub fn new(inner: Reporter) -> Self {
        Self {
            inner,
            job_id: uuid::Uuid::new_v4().simple().to_string().into(),
            state: Arc::default(),
        }
    }
    /// Emits in sequence order; an event that fails to send advances nothing.
    /// `percent` is overall completion and never decreases.
    pub async fn emit(&self, event: Event, token: &CancellationToken) -> Result<()> {
        let mut event = event.stamped();
        let mut state = self.state.lock().await;
        event.job_id = self.job_id.to_string();
        event.sequence = state.sequence + 1;
        let finished = event.finishes();
        let percent = if finished && event.kind == "complete" {
            COMPLETE
        } else {
            event
                .percent
                .filter(|percent| percent.is_finite())
                .unwrap_or(state.percent)
                .clamp(state.percent, COMPLETE)
        };
        event.percent = Some(percent);
        let phase = event.phase.clone();
        self.inner.emit(event, token).await?;
        state.sequence += 1;
        state.percent = percent;
        state.finished |= finished;
        if !phase.is_empty() {
            state.phase = phase;
        }
        Ok(())
    }
    /// Reports a run that ended without its own final event. A cancelled run
    /// reports too, so this does not observe cancellation.
    pub async fn fail(&self, error: &str) {
        let phase = {
            let state = self.state.lock().await;
            if state.finished {
                return;
            }
            state.phase.clone()
        };
        let phase = if phase.is_empty() {
            "dependencies"
        } else {
            &phase
        };
        let mut event = Event::new("error", phase);
        event.error = error.into();
        let token = CancellationToken::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.emit(event, &token)).await;
    }
}

/// Longest accepted event, without its newline.
const MAX_LINE: usize = 1024 * 1024;
/// Connections a listener can hold before the server accepts them.
const MAX_BACKLOG: usize = 4096;
/// Bytes read from one peer after the drain grace, which exceeds what a kernel
/// buffers for a connection, so only a peer that keeps writing is cut off.
const MAX_BUFFERED: usize = 64 * 1024 * 1024;
/// How long a peer that stays open after the child exits can still send.
const DRAIN: Duration = Duration::from_millis(200);

enum Listener {
    Tcp(TcpListener),
    #[cfg(unix)]
    Unix(UnixListener),
}
impl Listener {
    async fn accept(&self) -> std::io::Result<Peer> {
        Ok(match self {
            Self::Tcp(l) => Peer::Tcp(l.accept().await?.0),
            #[cfg(unix)]
            Self::Unix(l) => Peer::Unix(l.accept().await?.0),
        })
    }
    /// Takes the connections the kernel accepted before the server did. The
    /// child may connect, send, and exit before Tokio polls accept, and polling
    /// an async accept once can miss unobserved reactor readiness.
    fn queued(self) -> std::io::Result<Vec<std::io::Result<Queued>>> {
        fn drain<T>(
            mut accept: impl FnMut() -> std::io::Result<T>,
            wrap: impl Fn(T) -> std::io::Result<Queued>,
        ) -> Vec<std::io::Result<Queued>> {
            let mut peers = Vec::new();
            while peers.len() < MAX_BACKLOG {
                match accept() {
                    Ok(peer) => peers.push(wrap(peer)),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(error) => {
                        peers.push(Err(error));
                        break;
                    }
                }
            }
            peers
        }
        Ok(match self {
            Self::Tcp(listener) => {
                let listener = listener.into_std()?;
                drain(
                    || listener.accept().map(|(peer, _)| peer),
                    |peer| {
                        peer.set_nonblocking(true)?;
                        Ok(Queued::Tcp(peer))
                    },
                )
            }
            #[cfg(unix)]
            Self::Unix(listener) => {
                let listener = listener.into_std()?;
                drain(
                    || listener.accept().map(|(peer, _)| peer),
                    |peer| {
                        peer.set_nonblocking(true)?;
                        Ok(Queued::Unix(peer))
                    },
                )
            }
        })
    }
}

enum Peer {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(UnixStream),
}
impl Peer {
    async fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Tcp(peer) => peer.read(buffer).await,
            #[cfg(unix)]
            Self::Unix(peer) => peer.read(buffer).await,
        }
    }
    fn into_queued(self) -> std::io::Result<Queued> {
        Ok(match self {
            Self::Tcp(peer) => Queued::Tcp(peer.into_std()?),
            #[cfg(unix)]
            Self::Unix(peer) => Queued::Unix(peer.into_std()?),
        })
    }
}

/// A nonblocking connection read directly from the kernel, so data that already
/// arrived does not depend on reactor readiness.
enum Queued {
    Tcp(std::net::TcpStream),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
}
impl std::io::Read for Queued {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Tcp(peer) => peer.read(buffer),
            #[cfg(unix)]
            Self::Unix(peer) => peer.read(buffer),
        }
    }
}

type Sender = mpsc::Sender<Result<Event>>;

/// Splits received bytes into events. Lines that are not events are ignored.
#[derive(Default)]
struct Lines(Vec<u8>);
impl Lines {
    async fn feed(&mut self, bytes: &[u8], sender: &Sender) -> std::result::Result<(), ()> {
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            let ends = part.ends_with(b"\n");
            self.0.extend_from_slice(part);
            if self.0.len() - usize::from(ends) > MAX_LINE {
                let _ = sender
                    .send(Err(Error::Invalid(
                        "invalid progress frame: line exceeds 1 MiB".into(),
                    )))
                    .await;
                return Err(());
            }
            if ends {
                self.flush(sender).await?;
            }
        }
        Ok(())
    }
    async fn flush(&mut self, sender: &Sender) -> std::result::Result<(), ()> {
        let line = std::mem::take(&mut self.0);
        match serde_json::from_slice(&line) {
            Ok(event) => sender.send(Ok(event)).await.map_err(|_| ()),
            Err(_) => Ok(()),
        }
    }
}

async fn read_peer(
    mut peer: Peer,
    sender: Sender,
    stop: CancellationToken,
    cancel: CancellationToken,
) {
    let mut lines = Lines::default();
    let mut buffer = vec![0; 8192];
    let read = async {
        loop {
            let count = tokio::select! {
                biased;
                _ = stop.cancelled() => break,
                read = peer.read(&mut buffer) => read.unwrap_or(0),
            };
            if count == 0 {
                let _ = lines.flush(&sender).await;
                return;
            }
            if lines.feed(&buffer[..count], &sender).await.is_err() {
                return;
            }
        }
        if let Ok(queued) = peer.into_queued() {
            read_queued(queued, lines, &sender).await;
        }
    };
    tokio::select! { biased; _ = cancel.cancelled() => {}, _ = read => {} }
}

/// Reads what the kernel holds for a peer, and what an open one still sends
/// during the drain grace.
async fn read_queued(mut peer: Queued, mut lines: Lines, sender: &Sender) {
    use std::io::{ErrorKind, Read};
    let deadline = tokio::time::Instant::now() + DRAIN;
    let mut buffer = vec![0; 8192];
    let mut late = 0;
    loop {
        let expired = tokio::time::Instant::now() >= deadline;
        match peer.read(&mut buffer) {
            Ok(0) => {
                let _ = lines.flush(sender).await;
                return;
            }
            Ok(count) => {
                if lines.feed(&buffer[..count], sender).await.is_err() {
                    return;
                }
                if expired {
                    late += count;
                }
                if late > MAX_BUFFERED {
                    return;
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock && !expired => {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Err(_) => return,
        }
    }
}

/// Receives one child's progress events.
pub struct Server {
    pub target: String,
    _directory: Option<tempfile::TempDir>,
    stop: CancellationToken,
    task: Option<JoinHandle<()>>,
    receiver: mpsc::Receiver<Result<Event>>,
}
impl Server {
    /// Listens on a Unix socket in a private directory below `directory`, or on
    /// loopback TCP where that is unavailable.
    pub async fn start(
        directory: &Path,
        force_tcp: bool,
        parent: &CancellationToken,
    ) -> Result<Self> {
        let mut private = None;
        let mut unix = None;
        #[cfg(unix)]
        if !force_tcp
            && let Ok(own) = tempfile::Builder::new()
                .prefix("fetch-mix-")
                .tempdir_in(directory)
        {
            let path = own.path().join("progress.sock");
            if let (Some(name), Ok(listener)) = (path.to_str(), UnixListener::bind(&path)) {
                unix = Some((Listener::Unix(listener), format!("unix://{name}")));
                private = Some(own);
            }
        }
        #[cfg(not(unix))]
        let _ = (directory, force_tcp, &mut unix, &mut private);
        let (listener, target) = match unix {
            Some(bound) => bound,
            None => {
                let listener = TcpListener::bind("127.0.0.1:0").await?;
                let target = format!("tcp://{}", listener.local_addr()?);
                (Listener::Tcp(listener), target)
            }
        };
        let stop = CancellationToken::new();
        let (sender, receiver) = mpsc::channel(128);
        let task = tokio::spawn(serve(listener, sender, stop.clone(), parent.clone()));
        Ok(Self {
            target,
            _directory: private,
            stop,
            task: Some(task),
            receiver,
        })
    }
    pub async fn next(&mut self) -> Option<Result<Event>> {
        self.receiver.recv().await
    }
    /// Stops accepting and returns the remaining events, including everything
    /// sent on connections the kernel accepted before this call.
    pub async fn finish(mut self) -> Result<Vec<Event>> {
        self.stop.cancel();
        let mut events = Vec::new();
        while let Some(event) = self.receiver.recv().await {
            events.push(event?)
        }
        if let Some(task) = self.task.take() {
            task.await
                .map_err(|e| Error::Invalid(format!("progress server: {e}")))?
        }
        Ok(events)
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(task) = self.task.take() {
            task.abort()
        }
    }
}
async fn serve(
    listener: Listener,
    sender: Sender,
    stop: CancellationToken,
    parent: CancellationToken,
) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = parent.cancelled() => return,
            _ = stop.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok(peer) => {
                    connections.spawn(read_peer(peer, sender.clone(), stop.clone(), parent.clone()));
                }
                Err(_) => break,
            },
            Some(_) = connections.join_next() => {}
        }
    }
    match listener.queued() {
        Ok(peers) => {
            for peer in peers {
                match peer {
                    Ok(peer) => {
                        let sender = sender.clone();
                        connections.spawn(async move {
                            read_queued(peer, Lines::default(), &sender).await
                        });
                    }
                    Err(error) => {
                        let _ = sender.send(Err(error.into())).await;
                    }
                }
            }
        }
        Err(error) => {
            let _ = sender.send(Err(error.into())).await;
        }
    }
    drop(sender);
    let drain = async { while connections.join_next().await.is_some() {} };
    tokio::select! { biased; _ = parent.cancelled() => {}, _ = drain => {} }
}
