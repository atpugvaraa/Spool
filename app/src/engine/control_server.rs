//! A localhost JSON-lines control server: each line `{"id", "method", "params"}`
//! is handed to the UI thread, and the reply line `{"id", "ok", "result" | "error"}`
//! is written back when the frame has handled it.
//!
//! Every connection's first line carries the launch's token, as the reference's
//! does (#480): the app writes it to a file only the user can read, and a client
//! reads it from there, so other local processes and web pages cannot drive the
//! app.
//!
//! Ported from figcraft's `apps/figcraft/src/control_server.rs`, as one connection
//! at a time: the reference serves up to eight with per-request gates and
//! timeouts, and that machinery waits for its own unit. What is here is the shape
//! the future design keeps (see `PENDING_ARCHITECTURE.md`): a blocking socket
//! thread, a queue into the single-threaded UI, and the reply out through the
//! same connection.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One request line waiting for the UI, and the gate its reply goes through.
pub struct Incoming {
    pub line: String,
    pub gate: Gate,
}

/// How long a connection waits for the UI's reply before it gives up.
const REPLY_WAIT: Duration = Duration::from_secs(60);

/// The longest a request's `timeoutMs` can make it wait: a client can raise the
/// wait, never lift it.
const MAX_TIMEOUT: Duration = Duration::from_secs(600);

/// How many connections are served at once.
const MAX_CONNECTIONS: usize = 8;

/// How many requests may wait for the UI at once: the shell takes them once a
/// frame, and a client that outruns it is told rather than queued forever.
const MAX_QUEUED_REQUESTS: usize = 8;

/// The longest request line: a longer one is refused and its connection closed.
const MAX_LINE: usize = 32 * 1024 * 1024;

/// Bytes of request lines all connections hold at once: a line is counted as it is
/// read and until its reply is written, so eight clients can't make the app hold
/// eight full lines.
const MAX_IN_FLIGHT: usize = 64 * 1024 * 1024;

/// How long a new connection has to show the token. A client sends it with its
/// first request, so a connection that stays silent this long is no client of ours
/// and gives its slot back. Shorter in tests, so waiting it out holds no test
/// thread for long.
#[cfg(not(test))]
const TOKEN_WAIT: Duration = Duration::from_secs(5);
#[cfg(test)]
const TOKEN_WAIT: Duration = Duration::from_millis(300);

/// How long the accepting thread waits after a failed accept. Accepting can keep
/// failing, for example while the process has no file descriptors left, and
/// retrying at once would keep a core busy until it recovers.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// How long binding keeps retrying a busy port: an app started again starts beside the
/// one ending, which still holds it.
const BIND_WAIT: Duration = Duration::from_secs(1);

/// One request's reply, between the socket thread and the UI.
///
/// The client may stop waiting (its timeout) while the UI still holds the
/// request: the gate is what decides who wins. Either the UI answers first and
/// the client consumes that reply, or the client gives up first and the UI's
/// answer is dropped - never both, and never neither.
/// The gate's shared state: the decision, and the reply sender.
type GateShared = Arc<(Mutex<GateState>, Mutex<Option<Sender<String>>>)>;

#[derive(Clone, Default)]
pub struct Gate(GateShared);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum GateState {
    /// Nobody has decided yet.
    #[default]
    Open,
    /// The UI's answer was taken: the client reads it.
    Answered,
    /// The client stopped waiting: the UI's answer is dropped.
    GivenUp,
}

impl Gate {
    /// The gate for a reply that goes back through `reply`.
    fn new(reply: Sender<String>) -> Self {
        Self(Arc::new((
            Mutex::new(GateState::Open),
            Mutex::new(Some(reply)),
        )))
    }

    /// The UI's answer: sent unless the client gave up. Whether it was sent.
    pub fn answer(&self, line: String) -> bool {
        let (state, reply) = &*self.0;
        let mut state = state.lock().unwrap_or_else(|poison| poison.into_inner());
        if *state != GateState::Open {
            return false;
        }
        *state = GateState::Answered;
        let reply = reply
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        reply.is_some_and(|reply| reply.send(line).is_ok())
    }

    /// The server is stopping: an answer not yet taken is dropped, and the
    /// connection waiting for it is let go.
    pub fn cancel(&self) {
        let (state, reply) = &*self.0;
        let mut state = state.lock().unwrap_or_else(|poison| poison.into_inner());
        if *state == GateState::Open {
            *state = GateState::GivenUp;
            reply
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take();
        }
    }

    /// The client stopped waiting: an answer that comes later is dropped, and
    /// one that is already in flight is taken instead. The reply, in that case.
    fn give_up(&self, wait: &Receiver<String>) -> Option<String> {
        let (state, _) = &*self.0;
        let mut state = state.lock().unwrap_or_else(|poison| poison.into_inner());
        match *state {
            GateState::Answered => wait.try_recv().ok(),
            _ => {
                *state = GateState::GivenUp;
                None
            }
        }
    }
}

/// How long a request waits: the default, or its own `timeoutMs` raised up to
/// [`MAX_TIMEOUT`].
fn timeout_of(line: &str) -> Duration {
    let asked = serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|line| line.get("timeoutMs")?.as_u64());
    match asked {
        Some(ms) => Duration::from_millis(ms).min(MAX_TIMEOUT),
        None => REPLY_WAIT,
    }
}

/// What a request that got no reply within its timeout is told. The UI may still hold
/// it: giving up drops the answer, not the request, so it may take effect later.
fn timeout_message(waited: Duration) -> String {
    let secs = waited.as_secs_f64().ceil();
    format!(
        "timed out after {secs} s waiting for the UI: the request may still take effect, but its reply is lost. Check the document before retrying"
    )
}

/// The running server: requests come out of it, and the shell answers them.
pub struct ControlServer {
    incoming: Receiver<Incoming>,
    port: u16,
    token: String,
    /// Set to stop the accept loop; the next connection wakes it.
    stop: Arc<AtomicBool>,
}

/// A launch token: 32 hex characters from the operating system's entropy, or -
/// where there is none to read - from the clock and the process, which a local
/// attacker could guess.
pub fn token() -> String {
    let mut bytes = [0u8; 16];
    #[cfg(unix)]
    let from_os = {
        use std::io::Read as _;
        std::fs::File::open("/dev/urandom")
            .and_then(|mut source| source.read_exact(&mut bytes))
            .is_ok()
    };
    #[cfg(unix)]
    if !from_os {
        // The clock and the process are weaker, but never all zeros.
        bytes = fallback_bytes();
    }
    #[cfg(not(unix))]
    {
        bytes = fallback_bytes();
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Token bytes where the operating system's entropy cannot be read: the clock and
/// the process, mixed - weaker, since a local attacker could guess them.
fn fallback_bytes() -> [u8; 16] {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    let mixed = now ^ u128::from(std::process::id()) << 64;
    mixed.to_le_bytes()
}

/// Whether `given` is `want`, compared in constant time over their bytes: a mismatch
/// anywhere takes as long as one at the end, so the token can't be guessed a byte at a
/// time from how long the check takes.
fn tokens_match(given: &str, want: &str) -> bool {
    let (given, want) = (given.as_bytes(), want.as_bytes());
    // A length difference always means "no match"; the loop runs over the longer
    // token so a length shows only in that difference, never in an early exit.
    let mut different = given.len() ^ want.len();
    for index in 0..given.len().max(want.len()) {
        let a = given.get(index).copied().unwrap_or(0);
        let b = want.get(index).copied().unwrap_or(0);
        different |= usize::from(a ^ b);
    }
    different == 0
}

/// Where a client finds the token: `SPOOL_CONTROL_TOKEN_FILE` if set, else the
/// user's configuration folder for Spool.
pub fn token_path() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("SPOOL_CONTROL_TOKEN_FILE") {
        return Some(std::path::PathBuf::from(path));
    }
    let dir = if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|home| std::path::PathBuf::from(home).join("Library/Application Support/Spool"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(|appdata| std::path::PathBuf::from(appdata).join("Spool"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
            })
            .map(|config| config.join("spool"))
    }?;
    Some(dir.join("control-token"))
}

/// Write `token` where a client reads it, readable by its user alone.
pub fn write_token(path: &std::path::Path, token: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        // Made 0600 from the start: a file written world-readable and then
        // chmodded is readable in between.
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?
            .write_all(token.as_bytes())?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, token)?;
    Ok(())
}

/// Bind `127.0.0.1:port`, retrying while another process holds it for up to `busy`.
fn bind(port: u16, busy: Duration) -> std::io::Result<TcpListener> {
    let since = Instant::now();
    loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Err(error)
                if error.kind() == std::io::ErrorKind::AddrInUse && since.elapsed() < busy =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            bound => return bound,
        }
    }
}

impl ControlServer {
    /// Listen on `port` (`0` picks a free one) and serve connections.
    ///
    /// The thread is detached: the listener closes when the process ends, and a
    /// connection that outlives the shell just sees its queue drop.
    pub fn start(port: u16) -> std::io::Result<Self> {
        let listener = bind(port, BIND_WAIT)?;
        let port = listener.local_addr()?.port();
        let token = token();
        let served = token.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let (tx, incoming) = std::sync::mpsc::sync_channel(MAX_QUEUED_REQUESTS);
        let served_tx = tx.clone();
        std::thread::Builder::new()
            .name("spool-control".to_owned())
            .spawn(move || {
                let serving = Arc::new(AtomicUsize::new(0));
                let budget = Arc::new(AtomicUsize::new(0));
                for stream in listener.incoming() {
                    // A wake-up connection after `stop` ends the loop instead.
                    if thread_stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let stream = match stream {
                        Ok(stream) => stream,
                        // Accepting can keep failing: back off instead of spinning.
                        Err(_) => {
                            std::thread::sleep(ACCEPT_RETRY);
                            continue;
                        }
                    };
                    // A connection over the limit is turned away rather than waiting.
                    if serving.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                        continue;
                    }
                    serving.fetch_add(1, Ordering::SeqCst);
                    let tx = served_tx.clone();
                    let token = served.clone();
                    let thread_slot = Arc::clone(&serving);
                    let budget = Arc::clone(&budget);
                    let connection_stop = Arc::clone(&thread_stop);
                    let started = std::thread::Builder::new()
                        .name("spool-control-connection".to_owned())
                        .spawn(move || {
                            serve(stream, &tx, &token, &budget, &connection_stop);
                            thread_slot.fetch_sub(1, Ordering::SeqCst);
                        });
                    if started.is_err() {
                        // The slot is given back, or a thread that never ran would
                        // hold it until the process ends.
                        serving.fetch_sub(1, Ordering::SeqCst);
                    }
                }
            })?;
        Ok(Self {
            incoming,
            port,
            token,
            stop,
        })
    }

    /// Stop serving: the accept loop ends when the next connection wakes it, and
    /// a client that connects after is never served. Lines the UI has not taken
    /// stay in the queue, which its owner drops.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // What waits for an answer is let go: its connection is closed, and a
        // later answer from the shell is dropped by its gate.
        while let Ok(incoming) = self.incoming.try_recv() {
            incoming.gate.cancel();
        }
        // The accept is blocking: a connection of our own wakes it.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }

    /// The launch token a client has to show.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// The port it listens on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The next request, if one arrived.
    pub fn try_recv(&self) -> Option<Incoming> {
        self.incoming.try_recv().ok()
    }
}

/// Bytes of a line reserved from the shared budget, given back when dropped.
struct Held<'a> {
    budget: &'a AtomicUsize,
    bytes: usize,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.budget.fetch_sub(self.bytes, Ordering::SeqCst);
    }
}

/// What [`read_line_by`] read.
enum Line<'a> {
    End,
    /// A line, its newline included if it had one; longer than [`MAX_LINE`] when it was too long.
    Read(Held<'a>),
    /// The connections hold [`MAX_IN_FLIGHT`] bytes already.
    Busy,
}

/// Read a line of at most [`MAX_LINE`] bytes plus its newline into `line`, taking its
/// bytes from `budget` as they arrive. With a `deadline` (an instant, and the socket
/// whose read timeout counts down to it) it ends then however the line arrives: a
/// client trickling bytes can't stretch it.
fn read_line_by<'a>(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    budget: &'a AtomicUsize,
    deadline: Option<(Instant, &TcpStream)>,
) -> std::io::Result<Line<'a>> {
    let mut held = Held { budget, bytes: 0 };
    loop {
        // Data already buffered is returned without a read; the timeout only bounds the next one.
        if let Some((at, socket)) = deadline {
            let left = at.saturating_duration_since(Instant::now());
            // A timeout that rounds down to zero would mean "wait forever": end instead.
            if left < Duration::from_millis(1) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "the token wait ended",
                ));
            }
            socket.set_read_timeout(Some(left))?;
        }
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(if line.is_empty() {
                Line::End
            } else {
                Line::Read(held)
            });
        }
        let room = MAX_LINE + 1 - line.len();
        let (take, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) if i < room => (i + 1, true),
            _ => (buf.len().min(room), false),
        };
        if budget
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |used| {
                used.checked_add(take)
                    .filter(|total| *total <= MAX_IN_FLIGHT)
            })
            .is_err()
        {
            return Ok(Line::Busy);
        }
        held.bytes += take;
        line.extend_from_slice(&buf[..take]);
        reader.consume(take);
        if done || line.len() > MAX_LINE {
            return Ok(Line::Read(held));
        }
    }
}

/// Queue one request line for the UI, or say why it was not.
fn enqueue(
    tx: &std::sync::mpsc::SyncSender<Incoming>,
    line: String,
    gate: Gate,
) -> Result<(), std::sync::mpsc::TrySendError<Incoming>> {
    tx.try_send(Incoming { line, gate })
}

/// Serve one connection until it closes: a line in, the UI's reply out.
///
/// The first line must carry the launch token; a connection that shows none within
/// [`TOKEN_WAIT`] - or shows the wrong one - is closed without an answer. A line
/// longer than [`MAX_LINE`] closes it too, and one that would put the connections
/// past [`MAX_IN_FLIGHT`] bytes is refused with an error.
fn serve(
    stream: TcpStream,
    tx: &std::sync::mpsc::SyncSender<Incoming>,
    token: &str,
    budget: &AtomicUsize,
    stop: &AtomicBool,
) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut shown = false;
    let token_by = Instant::now() + TOKEN_WAIT;
    loop {
        // A new buffer each time: an idle connection keeps no large line's capacity.
        let mut line = Vec::new();
        let deadline = (!shown).then_some((token_by, &writer));
        // The line's bytes stay counted until its reply is written.
        let _held = match read_line_by(&mut reader, &mut line, budget, deadline) {
            Ok(Line::End) => break,
            Ok(Line::Read(held)) => held,
            Ok(Line::Busy) => {
                let error =
                    "the control server holds too many large requests: retry when they are answered";
                let _ = writeln!(
                    writer,
                    "{}",
                    serde_json::json!({"id": null, "ok": false, "error": error})
                );
                break;
            }
            // A read error, or the token wait ending.
            Err(_) => break,
        };
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if line.len() > MAX_LINE {
            break;
        }
        let Ok(line) = String::from_utf8(line) else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        // The server stopped: nothing new is taken.
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if !shown {
            let shown_token = serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .and_then(|line| line.get("token")?.as_str().map(str::to_owned));
            let carries = shown_token
                .as_deref()
                .is_some_and(|shown| tokens_match(shown, token));
            if !carries {
                break;
            }
            shown = true;
            let _ = writer.set_read_timeout(None);
        }
        // The request's id, for an error that has to answer in its place.
        let id = serde_json::from_str::<serde_json::Value>(&line)
            .ok()
            .and_then(|line| line.get("id").cloned())
            .unwrap_or(serde_json::Value::Null);
        let timeout = timeout_of(&line);
        let (reply, wait) = channel();
        let gate = Gate::new(reply);
        match enqueue(tx, line, gate.clone()) {
            Ok(()) => {}
            // The UI is not keeping up: the client is told and the connection ends.
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                let _ = writeln!(
                    writer,
                    r#"{{"id":null,"ok":false,"error":"too many requests are waiting for the UI"}}"#
                );
                let _ = writer.flush();
                break;
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => break,
        }
        let text = match wait.recv_timeout(timeout) {
            Ok(text) => text,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => match gate.give_up(&wait) {
                // The answer was already in flight: it is the reply.
                Some(text) => text,
                // Nothing came: say so, and keep the connection for the next request.
                None => serde_json::json!({
                    "id": id,
                    "ok": false,
                    "error": timeout_message(timeout),
                })
                .to_string(),
            },
            // The UI went away: the connection ends.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if writeln!(writer, "{text}").is_err() {
            break;
        }
        let _ = writer.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    #[test]
    fn a_line_goes_to_the_ui_and_its_reply_comes_back() {
        let server = ControlServer::start(0).expect("a free port");
        let mut client =
            TcpStream::connect(("127.0.0.1", server.port())).expect("the server accepts");
        writeln!(
            client,
            r#"{{"id":1,"method":"ui.inspect","params":{{}},"token":"{}"}}"#,
            server.token()
        )
        .expect("written");
        client.flush().expect("flushed");
        // The socket thread reads on its own time: wait for the line.
        let started = std::time::Instant::now();
        let incoming = loop {
            if let Some(incoming) = server.try_recv() {
                break incoming;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "the line arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(incoming.line.contains("ui.inspect"));
        assert!(incoming
            .gate
            .answer(r#"{"id":1,"ok":true,"result":{}}"#.to_owned()));
        let mut line = String::new();
        BufReader::new(client).read_line(&mut line).expect("read");
        assert_eq!(line.trim(), r#"{"id":1,"ok":true,"result":{}}"#);
    }

    #[test]
    fn a_gate_lets_one_side_win() {
        let (reply, wait) = channel();
        let gate = Gate::new(reply);
        assert_eq!(gate.give_up(&wait), None, "the client gives up first");
        assert!(!gate.answer("late".to_owned()), "the answer is dropped");
        assert!(wait.try_recv().is_err(), "and nothing was sent");
        let (reply, wait) = channel();
        let gate = Gate::new(reply);
        assert!(gate.answer("now".to_owned()));
        assert_eq!(
            gate.give_up(&wait),
            Some("now".to_owned()),
            "a client giving up on an answered gate takes the reply"
        );
    }

    #[test]
    fn a_timeout_is_the_clients_own_up_to_the_cap() {
        assert_eq!(timeout_of("{}"), REPLY_WAIT);
        assert_eq!(timeout_of(r#"{"timeoutMs": 5000}"#), Duration::from_secs(5));
        assert_eq!(timeout_of(r#"{"timeoutMs": 999999999}"#), MAX_TIMEOUT);
    }

    #[test]
    fn a_token_is_only_matched_whole() {
        assert!(tokens_match("abcd", "abcd"));
        assert!(!tokens_match("abce", "abcd"), "same length, one byte off");
        assert!(!tokens_match("abc", "abcd"), "shorter");
        assert!(!tokens_match("abcde", "abcd"), "longer");
    }

    #[test]
    fn a_timed_out_request_is_answered_with_an_error() {
        let server = ControlServer::start(0).expect("a free port");
        let mut client = TcpStream::connect(("127.0.0.1", server.port())).expect("accepts");
        client.set_read_timeout(Some(Duration::from_secs(5))).ok();
        writeln!(
            client,
            r#"{{"id":7,"method":"ui.inspect","params":{{}},"timeoutMs":100,"token":"{}"}}"#,
            server.token()
        )
        .expect("written");
        // The line reaches the UI, which never answers it: the wait ends on its own.
        let started = std::time::Instant::now();
        let incoming = loop {
            if let Some(incoming) = server.try_recv() {
                break incoming;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "the line arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        drop(incoming);
        let mut line = String::new();
        BufReader::new(client).read_line(&mut line).expect("read");
        let reply: serde_json::Value = serde_json::from_str(line.trim()).expect("a JSON line");
        assert_eq!(reply.get("id"), Some(&serde_json::json!(7)), "{reply}");
        assert_eq!(reply.get("ok"), Some(&serde_json::json!(false)), "{reply}");
        assert!(
            reply
                .get("error")
                .and_then(|error| error.as_str())
                .is_some_and(|error| error.contains("timed out")),
            "an error line: {reply}"
        );
    }

    #[test]
    fn two_connections_are_served_at_once() {
        let server = ControlServer::start(0).expect("a port");
        let token = server.token().to_owned();
        let mut clients: Vec<TcpStream> = (0..2)
            .map(|_| TcpStream::connect(("127.0.0.1", server.port())).expect("accepts"))
            .collect();
        for (index, client) in clients.iter_mut().enumerate() {
            writeln!(
                client,
                r#"{{"id":{index},"method":"ui.inspect","params":{{}},"token":"{token}"}}"#
            )
            .expect("written");
        }
        // Both connections' lines arrive without either being answered first.
        let started = std::time::Instant::now();
        let mut waiting = Vec::new();
        while waiting.len() < 2 {
            if let Some(incoming) = server.try_recv() {
                waiting.push(incoming);
            }
            assert!(started.elapsed() < Duration::from_secs(5), "both arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        for incoming in waiting {
            assert!(incoming.gate.answer("ok".to_owned()));
        }
        for client in clients {
            client.set_read_timeout(Some(Duration::from_secs(2))).ok();
            let mut line = String::new();
            BufReader::new(client).read_line(&mut line).expect("read");
            assert_eq!(line.trim(), "ok");
        }
    }

    #[test]
    fn stopping_lets_waiting_requests_go() {
        let server = ControlServer::start(0).expect("a port");
        let port = server.port();
        let token = server.token().to_owned();
        let mut client = TcpStream::connect(("127.0.0.1", port)).expect("accepts");
        writeln!(
            client,
            r#"{{"id":1,"method":"ui.inspect","params":{{}},"token":"{token}"}}"#
        )
        .expect("written");
        // Let the line reach the queue.
        std::thread::sleep(Duration::from_millis(100));
        server.stop();
        client.set_read_timeout(Some(Duration::from_secs(2))).ok();
        let mut line = String::new();
        let read = BufReader::new(client).read_line(&mut line);
        assert!(
            matches!(read, Ok(0) | Err(_)),
            "the connection is let go, not answered: {read:?}"
        );
        assert!(line.is_empty());
    }

    #[test]
    fn the_queue_is_bounded() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let gate = || Gate::new(channel().0);
        assert!(enqueue(&tx, "one".to_owned(), gate()).is_ok());
        assert!(
            matches!(
                enqueue(&tx, "two".to_owned(), gate()),
                Err(std::sync::mpsc::TrySendError::Full(_))
            ),
            "a full queue refuses instead of waiting"
        );
        drop(rx);
        assert!(
            matches!(
                enqueue(&tx, "three".to_owned(), gate()),
                Err(std::sync::mpsc::TrySendError::Disconnected(_))
            ),
            "a gone UI is not a full queue"
        );
    }

    #[test]
    fn a_stopped_server_serves_nothing() {
        let server = ControlServer::start(0).expect("a port");
        let port = server.port();
        server.stop();
        // The listener may already be gone, which serves nothing either.
        let Ok(mut client) = TcpStream::connect(("127.0.0.1", port)) else {
            return;
        };
        let _ = writeln!(client, "{{}}");
        client
            .set_read_timeout(Some(Duration::from_millis(300)))
            .ok();
        let mut line = String::new();
        let read = BufReader::new(client).read_line(&mut line);
        assert!(
            read.is_err() || line.is_empty(),
            "nothing is answered: {line:?}"
        );
        assert!(server.try_recv().is_none(), "and nothing reaches the UI");
    }

    #[test]
    fn a_connection_without_the_token_is_closed() {
        let server = ControlServer::start(0).expect("a free port");
        let mut client = TcpStream::connect(("127.0.0.1", server.port())).expect("accepts");
        client.set_read_timeout(Some(Duration::from_secs(2))).ok();
        writeln!(
            client,
            r#"{{"id":1,"method":"ui.inspect","params":{{}},"token":"not the token"}}"#
        )
        .expect("written");
        let mut line = String::new();
        let read = BufReader::new(client).read_line(&mut line);
        // The server hangs up: end of the stream, and no answer.
        assert!(
            matches!(read, Ok(0) | Err(_)),
            "closed, not answered: {read:?}"
        );
        assert!(line.is_empty(), "no reply line: {line:?}");
        assert!(server.try_recv().is_none(), "nothing reached the UI");
    }

    #[test]
    fn a_wrong_token_of_the_same_length_is_refused() {
        let server = ControlServer::start(0).expect("a free port");
        let mut wrong = server.token().as_bytes().to_vec();
        wrong[0] = if wrong[0] == b'0' { b'1' } else { b'0' };
        let wrong = String::from_utf8(wrong).expect("hex characters");
        assert_eq!(wrong.len(), server.token().len(), "same length");
        assert_ne!(wrong, server.token(), "but not the token");
        let mut client = TcpStream::connect(("127.0.0.1", server.port())).expect("accepts");
        client.set_read_timeout(Some(Duration::from_secs(2))).ok();
        writeln!(
            client,
            r#"{{"id":1,"method":"ui.inspect","params":{{}},"token":"{wrong}"}}"#
        )
        .expect("written");
        let mut line = String::new();
        let read = BufReader::new(client).read_line(&mut line);
        // The server hangs up: end of the stream, and no answer.
        assert!(
            matches!(read, Ok(0) | Err(_)),
            "closed, not answered: {read:?}"
        );
        assert!(line.is_empty(), "no reply line: {line:?}");
        assert!(server.try_recv().is_none(), "nothing reached the UI");
    }

    #[test]
    fn a_connection_silent_at_the_token_wait_is_closed() {
        let server = ControlServer::start(0).expect("a free port");
        let client = TcpStream::connect(("127.0.0.1", server.port())).expect("accepts");
        client.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let mut line = String::new();
        let read = BufReader::new(client).read_line(&mut line);
        match read {
            Ok(0) => {}
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            other => panic!("the silent connection is closed, not left open: {other:?}"),
        }
        assert!(line.is_empty(), "no reply line: {line:?}");
        assert!(server.try_recv().is_none(), "nothing reached the UI");
    }

    #[test]
    fn an_oversized_line_is_closed_without_reaching_the_ui() {
        let server = ControlServer::start(0).expect("a free port");
        let mut client = TcpStream::connect(("127.0.0.1", server.port())).expect("accepts");
        client.set_read_timeout(Some(Duration::from_secs(10))).ok();
        // The token line first: the oversized line below is then read with no deadline.
        writeln!(
            client,
            r#"{{"id":0,"method":"ui.inspect","params":{{}},"token":"{}"}}"#,
            server.token()
        )
        .expect("written");
        let started = std::time::Instant::now();
        let incoming = loop {
            if let Some(incoming) = server.try_recv() {
                break incoming;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "the line arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(incoming.gate.answer("ok".to_owned()));
        let mut reply = String::new();
        BufReader::new(client.try_clone().expect("a handle"))
            .read_line(&mut reply)
            .expect("read");
        assert_eq!(reply.trim(), "ok");
        // A line past the cap is refused: the server hangs up, and the UI sees nothing.
        client
            .write_all(&vec![b'a'; MAX_LINE + 1])
            .expect("written");
        let mut rest = Vec::new();
        match BufReader::new(client).read_to_end(&mut rest) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            Err(error) => panic!("the connection is closed: {error}"),
        }
        assert!(rest.is_empty(), "no reply line: {} bytes", rest.len());
        assert!(server.try_recv().is_none(), "nothing reached the UI");
    }

    #[test]
    fn the_token_file_is_the_users_alone() {
        let dir = std::env::temp_dir().join(format!("spool-token-{}", std::process::id()));
        let path = dir.join("control-token");
        write_token(&path, "abc").expect("written");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "abc");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "only its user reads it");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_busy_port_is_retried_briefly() {
        let held = TcpListener::bind(("127.0.0.1", 0)).expect("a free port");
        let port = held.local_addr().expect("its address").port();
        let busy = bind(port, Duration::ZERO).expect_err("the port is held");
        assert_eq!(busy.kind(), std::io::ErrorKind::AddrInUse);
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        let bound = bind(port, Duration::from_secs(2));
        release.join().expect("released");
        assert!(bound.is_ok(), "bound once the other listener let go");
    }
}
