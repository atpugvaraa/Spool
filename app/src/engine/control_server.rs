//! A localhost JSON-lines control server: each line `{"id", "method", "params"}`
//! is handed to the UI thread, and the reply line `{"id", "ok", "result" | "error"}`
//! is written back when the frame has handled it.
//!
//! Ported from figcraft's `apps/figcraft/src/control_server.rs`, as one connection
//! at a time: the reference serves up to eight with a launch token, per-request
//! gates and timeouts, and that machinery waits for its own unit. What is here is
//! the shape the future design keeps (see `PENDING_ARCHITECTURE.md`): a blocking
//! socket thread, a queue into the single-threaded UI, and the reply out through
//! the same connection.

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
}

impl ControlServer {
    /// Listen on `port` (`0` picks a free one) and serve connections.
    ///
    /// The thread is detached: the listener closes when the process ends, and a
    /// connection that outlives the shell just sees its queue drop.
    pub fn start(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let port = listener.local_addr()?.port();
        let (tx, incoming) = channel();
        std::thread::Builder::new()
            .name("spool-control".to_owned())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    serve(stream, &tx);
                }
            })?;
        Ok(Self { incoming, port })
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
fn serve(stream: TcpStream, tx: &Sender<Incoming>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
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
        writeln!(client, r#"{{"id":1,"method":"ui.inspect","params":{{}}}}"#).expect("written");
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
}
