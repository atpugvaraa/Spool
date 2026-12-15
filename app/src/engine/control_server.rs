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
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

/// One request line waiting for the UI, and the way its reply goes back.
pub struct Incoming {
    pub line: String,
    pub reply: Sender<String>,
}

/// How long a connection waits for the UI's reply before it gives up.
const REPLY_WAIT: Duration = Duration::from_secs(60);

/// The running server: requests come out of it, and the shell answers them.
pub struct ControlServer {
    incoming: Receiver<Incoming>,
    port: u16,
    token: String,
}

/// A launch token: 32 hex characters from the operating system's entropy, or -
/// where there is none to read - from the clock and the process, which a local
/// attacker could guess.
pub fn token() -> String {
    let mut bytes = [0u8; 16];
    #[cfg(unix)]
    {
        use std::io::Read as _;
        if let Ok(mut source) = std::fs::File::open("/dev/urandom") {
            let _ = source.read_exact(&mut bytes);
        }
    }
    #[cfg(not(unix))]
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or_default();
        let mixed = now ^ u128::from(std::process::id()) << 64;
        bytes.copy_from_slice(&mixed.to_le_bytes());
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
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
    std::fs::write(path, token)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

impl ControlServer {
    /// Listen on `port` (`0` picks a free one) and serve connections.
    ///
    /// The thread is detached: the listener closes when the process ends, and a
    /// connection that outlives the shell just sees its queue drop.
    pub fn start(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let port = listener.local_addr()?.port();
        let token = token();
        let served = token.clone();
        let (tx, incoming) = channel();
        std::thread::Builder::new()
            .name("spool-control".to_owned())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    serve(stream, &tx, &served);
                }
            })?;
        Ok(Self {
            incoming,
            port,
            token,
        })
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

/// Serve one connection until it closes: a line in, the UI's reply out.
///
/// The first line must carry the launch token; a connection without it is
/// closed without an answer.
fn serve(stream: TcpStream, tx: &Sender<Incoming>, token: &str) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let reader = BufReader::new(stream);
    let mut first = true;
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if first {
            first = false;
            let shown = serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .and_then(|line| line.get("token")?.as_str().map(str::to_owned));
            if shown.as_deref() != Some(token) {
                break;
            }
        }
        let (reply, wait) = channel();
        if tx.send(Incoming { line, reply }).is_err() {
            break;
        }
        match wait.recv_timeout(REPLY_WAIT) {
            Ok(text) => {
                if writeln!(writer, "{text}").is_err() {
                    break;
                }
                let _ = writer.flush();
            }
            // The UI went away, or never answered: the connection ends.
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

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
        incoming
            .reply
            .send(r#"{"id":1,"ok":true,"result":{}}"#.to_owned())
            .expect("the reply goes back");
        let mut line = String::new();
        BufReader::new(client).read_line(&mut line).expect("read");
        assert_eq!(line.trim(), r#"{"id":1,"ok":true,"result":{}}"#);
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
}
