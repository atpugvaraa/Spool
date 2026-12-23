//! The coding agents someone already has, run by Spool's chat box (`shell/ask.rs`).
//!
//! Spool brings no model of its own: it starts the agent's own command line program, which is
//! signed in as the person using it, in a folder that holds one branch of the design. Each agent
//! is limited to changing files in that folder, by the agent's own means.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Claude,
    Codex,
    Antigravity,
}

/// An agent found on this computer.
#[derive(Clone, Debug)]
pub struct Agent {
    pub name: &'static str,
    /// What to run in a terminal to sign in.
    pub command: &'static str,
    kind: Kind,
    program: PathBuf,
}

const KNOWN: [(Kind, &str, &str); 3] = [
    (Kind::Claude, "Claude Code", "claude"),
    (Kind::Codex, "Codex", "codex"),
    (Kind::Antigravity, "Antigravity", "agy"),
];

/// How to design well with what Spool can show. Written for Spool after reading
/// emilkowalski/skills and Devilkil/social-media-ad-design-skill (both MIT).
const DESIGN: &str = include_str!("agents/design.md");

/// What an agent is told before the first request.
pub fn rules() -> String {
    format!(
        "You are the design assistant inside Spool, a design editor. The current folder is the \
design: change its files to do what the person asks, then say in one or two short sentences what \
you changed. Talk about the design, never about files or code. If the request is a question, \
answer it and change nothing.

Change the files with your own file reading, writing and editing tools only. Do not run commands \
and do not write scripts, not even to check your work: they are refused, and end it half done. To \
change much of a file, write the whole file again.

How a design is stored:
- HTML files hold the layers. Every layer is one element with a data-spool-id no other layer has, \
such as hero-title. Text goes in a layer of its own.
- A drawing is one layer: an inline svg with a data-spool-id, a viewBox, and a width and height in \
the CSS. Everything curved, tilted, outlined, patterned or cut to shape goes in one, and so does \
lettering with a font, a weight, a slant or letter spacing: font-family, font-weight, font-style \
and letter-spacing work there. Inside it use path, rect, circle, ellipse, line, polygon, text, g, \
transform, defs, linearGradient, radialGradient, clipPath, mask and use, with plain attributes: no \
CSS, no script and no animation. Give its parts an id that names them. Make a rich picture from \
several drawings on top of each other, each a layer of its own.
- A picture that is in the design's folder is shown with <image href=\"assets/name.png\"> inside a \
drawing, and cut out by putting a clipPath on it. There is no img. Never link to a picture on the web.
- CSS files hold how layers look. A selector is one class, id or tag. Lengths are plain px and \
colours are hex.
- Only these CSS properties are shown, so use no others: {}. There are no fonts, font weights, \
shadows, gradients, grids, media queries, pseudo-classes, combinators or @rules. Write a border \
as `border: 1px solid #rrggbb`.
- Arrange layers with display: flex, flex-direction, gap, padding, justify-content and \
align-items on their parent, or place one yourself with position: absolute; left and top, measured \
from its parent. Keep to the way the design already does it.
- A design that is one empty frame is a blank page: design on that frame, and make it as tall as \
what you put in it.
- Text and flex layers without a width or height are as large as what is in them. Nothing \
stretches: give a layer that should be wider a width. Every other layer needs both.
- Leave lamine.yaml alone: Spool keeps it.

{DESIGN}",
        spool_source::reader::OWNER_A_APPLIED.join(", ")
    )
}

/// What an agent that stopped at something it may not do is told.
pub const GO_ON: &str = "That was refused: commands and scripts are not allowed here. Make the \
whole change with your file reading, writing and editing tools only, and then say in one or two \
short sentences what you changed.";

/// Where command line programs are. An app opened from the Finder is given almost no `PATH`.
fn places() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut places: Vec<PathBuf> = std::env::split_paths(&path).collect();
    if let Some(home) = std::env::home_dir() {
        places.push(home.join(".local/bin"));
    }
    places.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    places
}

/// The agents on this computer.
pub fn installed() -> Vec<Agent> {
    let places = places();
    let found = KNOWN.iter().filter_map(|&(kind, name, command)| {
        let file = format!("{command}{}", std::env::consts::EXE_SUFFIX);
        let program = places.iter().map(|place| place.join(&file));
        let program = program.into_iter().find(|program| program.is_file())?;
        Some(Agent {
            name,
            command,
            kind,
            program,
        })
    });
    found.collect()
}

/// Something an agent did, as it happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The conversation, to go on with it later.
    Conversation(String),
    /// It is changing the design, rather than reading it.
    Changing,
    /// It wanted to do something it may not, and stopped there.
    Refused,
    /// A piece of what it is saying.
    Saying(String),
    /// Its answer.
    Said(String),
    Failed(String),
    /// Nothing more comes.
    Over,
}

/// An agent at work. Dropping it stops the agent.
pub struct Run {
    child: Child,
    news: Receiver<News>,
}

impl Agent {
    /// Ask for `request` in `folder`, going on with `conversation` when there is one.
    pub fn ask(
        &self,
        request: &str,
        folder: &Path,
        conversation: Option<&str>,
    ) -> std::io::Result<Run> {
        let mut command = Command::new(&self.program);
        command
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Ok(path) = std::env::join_paths(places()) {
            command.env("PATH", path);
        }
        match self.kind {
            // Without the person's own rules, skills and servers, which are about code.
            Kind::Claude => {
                command.args(["-p", "--safe-mode", "--verbose"]);
                command.args(["--output-format", "stream-json"]);
                command.args(["--permission-mode", "acceptEdits"]);
                command.args(["--tools", "Read,Edit,Write,Glob,Grep"]);
                if let Some(conversation) = conversation {
                    command.args(["--resume", conversation]);
                }
            }
            Kind::Codex => {
                command.args(["exec", "--json", "--skip-git-repo-check"]);
                command.args(["--sandbox", "workspace-write"]);
                if let Some(conversation) = conversation {
                    command.args(["resume", conversation]);
                }
                command.arg("-");
            }
            Kind::Antigravity => {
                command.args(["--mode", "accept-edits", "--sandbox"]);
                command.args(["--disable-slash-commands", "--output-format", "stream-json"]);
                if let Some(conversation) = conversation {
                    command.args(["--conversation", conversation]);
                }
                // It takes the request here only. One argument, so it is never read as a flag.
                command.arg(format!("--print={request}"));
            }
        }
        // A group of its own: the programs it starts are stopped with it.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            if self.kind != Kind::Antigravity {
                // One that ends without reading says why itself.
                let _ = stdin.write_all(request.as_bytes());
            }
        }
        let (send, news) = channel();
        if let (Some(out), Some(errors)) = (child.stdout.take(), child.stderr.take()) {
            let kind = self.kind;
            std::thread::spawn(move || listen(kind, out, errors, &send));
        }
        Ok(Run { child, news })
    }
}

impl Run {
    /// What came since the last time.
    pub fn news(&self) -> Vec<News> {
        self.news.try_iter().collect()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // One that is over already has nothing left to stop.
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let id = self.child.id();
        let mut stop = if cfg!(windows) {
            let mut stop = Command::new("taskkill");
            stop.args(["/T", "/F", "/PID", &id.to_string()]);
            stop
        } else {
            let mut stop = Command::new("kill");
            stop.args(["-TERM", "--", &format!("-{id}")]);
            stop
        };
        let _ = stop.stdout(Stdio::null()).stderr(Stdio::null()).status();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn listen(kind: Kind, out: impl Read, mut errors: impl Read + Send + 'static, send: &Sender<News>) {
    // Read as it comes, or a talkative agent would wait forever for room to write.
    let errors = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = errors.read_to_end(&mut text);
        String::from_utf8_lossy(&text).trim().to_owned()
    });
    let mut answered = false;
    let mut saying = String::new();
    for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
        let Ok(line) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        for mut news in read(kind, &line) {
            // Antigravity can end with no answer when it gave it piece by piece before.
            match &mut news {
                News::Saying(part) => {
                    saying.push_str(part);
                    continue;
                }
                News::Changing => saying.clear(),
                News::Said(text) if text.is_empty() => saying.trim().clone_into(text),
                _ => {}
            }
            answered |= matches!(news, News::Said(_) | News::Failed(_) | News::Refused);
            let _ = send.send(news);
        }
    }
    let errors = errors.join().unwrap_or_default();
    if !answered {
        let last = errors
            .lines()
            .last()
            .unwrap_or("It ended without an answer.");
        let _ = send.send(News::Failed(last.to_owned()));
    }
    let _ = send.send(News::Over);
}

/// What one line of an agent's output says.
fn read(kind: Kind, line: &Value) -> Vec<News> {
    let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_owned();
    let conversation = |value: &Value| value.as_str().map(|id| News::Conversation(id.to_owned()));
    let answer = |good: bool, said: String| match good {
        true => News::Said(said),
        false => News::Failed(said),
    };
    let news = match kind {
        Kind::Claude => match line["type"].as_str() {
            Some("system") => conversation(&line["session_id"]),
            Some("assistant") => {
                let parts = line["message"]["content"].as_array();
                let mut parts = parts.into_iter().flatten();
                let changes =
                    parts.any(|part| matches!(part["name"].as_str(), Some("Edit" | "Write")));
                changes.then_some(News::Changing)
            }
            Some("result") => Some(answer(line["is_error"] != true, text(&line["result"]))),
            _ => None,
        },
        Kind::Codex => match (line["type"].as_str(), line["item"]["type"].as_str()) {
            (Some("thread.started"), _) => conversation(&line["thread_id"]),
            (Some("item.started" | "item.completed"), Some("file_change")) => Some(News::Changing),
            (Some("item.completed"), Some("agent_message")) => {
                Some(News::Said(text(&line["item"]["text"])))
            }
            (Some("turn.failed"), _) => Some(News::Failed(text(&line["error"]["message"]))),
            _ => None,
        },
        Kind::Antigravity => match line["event"].as_str() {
            Some("init") => conversation(&line["conversation_id"]),
            Some("step_update") if line["step_update"]["text_delta"].is_string() => {
                let part = line["step_update"]["text_delta"].as_str();
                part.map(|part| News::Saying(part.to_owned()))
            }
            Some("step_update") => {
                let tool = line["step_update"]["tool_name"]
                    .as_str()
                    .unwrap_or_default();
                let changes = ["edit", "write", "replace"]
                    .iter()
                    .any(|verb| tool.contains(verb));
                changes.then_some(News::Changing)
            }
            Some("result") => {
                let result = &line["result"];
                let good = result["status"] == "SUCCESS";
                let said = [&result["response"], &result["error"]].map(text);
                let said = said.into_iter().find(|said| !said.is_empty());
                let refused = result["denied_actions"].as_array();
                match said {
                    None if refused.is_some_and(|refused| !refused.is_empty()) => {
                        Some(News::Refused)
                    }
                    said => Some(answer(good, said.unwrap_or_default())),
                }
            }
            _ => None,
        },
    };
    news.into_iter().collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    fn all(kind: Kind, lines: &[Value]) -> Vec<News> {
        lines.iter().flat_map(|line| read(kind, line)).collect()
    }

    // The lines are as the programs wrote them: Claude Code 2.1.345, Codex 0.159.3 and
    // Antigravity 1.6.3.

    #[test]
    fn claude_code_is_understood() {
        let lines = [
            json!({"type": "system", "subtype": "init", "session_id": "s1"}),
            json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "On it."}]}}),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Edit"}]}}),
            json!({"type": "result", "is_error": false, "result": "Warmer now.\n"}),
        ];
        let expected = [
            News::Conversation("s1".into()),
            News::Changing,
            News::Said("Warmer now.".into()),
        ];
        assert_eq!(all(Kind::Claude, &lines), expected);
        let failed = json!({"type": "result", "subtype": "success", "is_error": true, "result": "OAuth session expired"});
        assert_eq!(
            all(Kind::Claude, &[failed]),
            [News::Failed("OAuth session expired".into())]
        );
    }

    #[test]
    fn codex_is_understood() {
        let lines = [
            json!({"type": "thread.started", "thread_id": "t1"}),
            // A complaint about its settings, not about the request.
            json!({"type": "item.completed", "item": {"type": "error", "message": "Codex is ignoring"}}),
            json!({"type": "item.completed", "item": {"type": "file_change"}}),
            json!({"type": "item.completed", "item": {"type": "agent_message", "text": "ready"}}),
            json!({"type": "turn.completed"}),
        ];
        let expected = [
            News::Conversation("t1".into()),
            News::Changing,
            News::Said("ready".into()),
        ];
        assert_eq!(all(Kind::Codex, &lines), expected);
    }

    #[test]
    fn antigravity_is_understood() {
        let lines = [
            json!({"event": "init", "conversation_id": "c1"}),
            json!({"event": "step_update", "step_update": {"tool_name": "read_file"}}),
            json!({"event": "step_update", "step_update": {"tool_name": "edit_file"}}),
            json!({"event": "result", "result": {"status": "SUCCESS", "response": "Done.\n"}}),
        ];
        let expected = [
            News::Conversation("c1".into()),
            News::Changing,
            News::Said("Done.".into()),
        ];
        assert_eq!(all(Kind::Antigravity, &lines), expected);
    }

    #[test]
    fn stopping_at_something_refused_is_not_an_answer() {
        let line = json!({"event": "result", "result": {"status": "SUCCESS", "response": "",
            "denied_actions": [{"action": "command", "display_name": "Bash"}]}});
        assert_eq!(all(Kind::Antigravity, &[line]), [News::Refused]);
    }

    #[test]
    fn an_answer_given_piece_by_piece_is_an_answer() {
        let lines = [
            r#"{"event":"step_update","step_update":{"text_delta":"Let me look."}}"#,
            r#"{"event":"step_update","step_update":{"tool_name":"edit_file"}}"#,
            r#"{"event":"step_update","step_update":{"text_delta":"I added "}}"#,
            r#"{"event":"step_update","step_update":{"text_delta":"an FAQ.\n"}}"#,
            r#"{"event":"result","result":{"status":"SUCCESS","response":""}}"#,
        ];
        let (send, news) = channel();
        let output = lines.join("\n");
        listen(
            Kind::Antigravity,
            output.as_bytes(),
            std::io::empty(),
            &send,
        );
        let news: Vec<News> = news.try_iter().collect();
        let expected = [
            News::Changing,
            News::Said("I added an FAQ.".into()),
            News::Over,
        ];
        assert_eq!(news, expected);
    }

    /// A stand-in for Codex: a program that writes what it does.
    #[cfg(unix)]
    pub(crate) fn stand_in(folder: &Path, script: &str) -> Agent {
        use std::os::unix::fs::PermissionsExt;
        let program = folder.join("agent");
        std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).expect("written");
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&program, mode).expect("runnable");
        Agent {
            name: "Stand-in",
            command: "agent",
            kind: Kind::Codex,
            program,
        }
    }

    #[cfg(unix)]
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("spool-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        folder
    }

    #[cfg(unix)]
    fn wait(run: &Run) -> Vec<News> {
        let mut news = Vec::new();
        for _ in 0..500 {
            news.extend(run.news());
            if news.last() == Some(&News::Over) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        news
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_is_given_the_request_and_works_in_the_folder() {
        let folder = folder("agent-asks");
        let script = r#"cat > asked.txt
echo '{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}'"#;
        let run = stand_in(&folder, script).ask("Make it warm", &folder, None);
        let news = wait(&run.expect("it starts"));
        assert_eq!(news, [News::Said("ok".into()), News::Over]);
        let asked = std::fs::read_to_string(folder.join("asked.txt")).expect("in the folder");
        assert_eq!(asked, "Make it warm");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_that_only_complains_has_failed() {
        let folder = folder("agent-fails");
        let run = stand_in(&folder, "echo 'not signed in' >&2; exit 1").ask("Hi", &folder, None);
        let news = wait(&run.expect("it starts"));
        assert_eq!(news, [News::Failed("not signed in".into()), News::Over]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[cfg(unix)]
    #[test]
    fn stopping_an_agent_stops_what_it_started() {
        let folder = folder("agent-stops");
        let script = "(sleep 1; echo late > late.txt) &\necho '{\"type\":\"thread.started\",\"thread_id\":\"t\"}'\nwait";
        let run = stand_in(&folder, script).ask("Hi", &folder, None);
        let run = run.expect("it starts");
        while run.news().is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(run);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(!folder.join("late.txt").exists(), "it went on working");
        let _ = std::fs::remove_dir_all(folder);
    }
}
