//! The control protocol's envelopes: a request line in, a reply line out, and
//! the `ui.input` event batch.
//!
//! The reference is figcraft's control server and UI side
//! (`apps/figcraft/src/control_server.rs`, `crates/ui-egui/src/control.rs`):
//!
//! - a request is `{id, method, params}`, with `id` null, `method` empty and
//!   `params` `{}` when the line leaves them out;
//! - a reply is `{id, ok: true, result}` or `{id, ok: false, error}`, and a line
//!   that is not JSON is answered with a null id and `bad JSON: …`;
//! - `ui.input` takes `{events: [...]}` where each event is one of `move`,
//!   `down`, `up`, `key`, `text`, `touch`, `scroll`, `leave`, `hold` or
//!   `gamepad`, at most [`MAX_INPUT_EVENTS`] of them.
//!
//! A key or gamepad event without `pressed` is a tap (press, then release);
//! `pressed: true` is a press alone and `pressed: false` a release alone, so a
//! held key is two calls. That is why the Rust events have separate press and
//! release variants instead of a `pressed: bool` parameter: a shared signature
//! never takes a bool that changes which event it makes.
//!
//! This module is protocol only: it parses and shapes JSON, and knows nothing
//! about GPUI, a window or a document.

use std::fmt;

use serde_json::{json, Value};

/// The most events one `ui.input` call applies; the reference takes the first
/// 256 and reports that as `queued`.
pub const MAX_INPUT_EVENTS: usize = 256;

// ---------------------------------------------------------------------------
// Requests and replies
// ---------------------------------------------------------------------------

/// One control request: the line's `id`, `method` and `params`.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

impl Request {
    /// Parse one JSON line. A line that is not JSON is the only failure: as in
    /// the reference, a JSON value without `method` is a request for an empty
    /// method, which the dispatcher then refuses as unknown.
    pub fn parse(line: &str) -> Result<Self, serde_json::Error> {
        let value: Value = serde_json::from_str(line)?;
        Ok(Self::from_json(&value))
    }

    /// Read a request from an already-parsed value.
    pub fn from_json(value: &Value) -> Self {
        Self {
            id: value.get("id").cloned().unwrap_or(Value::Null),
            method: value
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            params: value.get("params").cloned().unwrap_or_else(|| json!({})),
        }
    }
}

/// One control reply: the request's id and either a result or an error.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: Value,
    pub result: Result<Value, String>,
}

impl Reply {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            id,
            result: Ok(result),
        }
    }

    pub fn error(id: Value, error: impl Into<String>) -> Self {
        Self {
            id,
            result: Err(error.into()),
        }
    }

    /// The reply to a line that is not JSON: a null id and `bad JSON: …`, as
    /// the reference writes it.
    pub fn bad_json(error: impl fmt::Display) -> Self {
        Self::error(Value::Null, format!("bad JSON: {error}"))
    }

    /// The line as the reference writes it: `{id, ok, result}` on success and
    /// `{id, ok: false, error}` on failure.
    pub fn to_json(&self) -> Value {
        match &self.result {
            Ok(result) => json!({"id": self.id, "ok": true, "result": result}),
            Err(error) => json!({"id": self.id, "ok": false, "error": error}),
        }
    }
}

// ---------------------------------------------------------------------------
// Input events
// ---------------------------------------------------------------------------

/// The modifier keys one input event carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub cmd: bool,
    pub ctrl: bool,
}

impl Modifiers {
    /// Read `shift`, `alt`, `cmd` and `ctrl` from an event or `hold` object;
    /// absent fields are up.
    pub fn from_json(value: &Value) -> Self {
        Self {
            shift: field(value, "shift"),
            alt: field(value, "alt"),
            cmd: field(value, "cmd"),
            ctrl: field(value, "ctrl"),
        }
    }

    /// Whether every modifier is up.
    pub fn is_empty(self) -> bool {
        !(self.shift || self.alt || self.cmd || self.ctrl)
    }
}

/// Which pointer button a `down` or `up` event is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerButton {
    #[default]
    Primary,
    Secondary,
}

/// Where a touch is in its gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Start,
    Move,
    End,
}

/// One raw window input event, as `ui.input` takes it.
///
/// The events name what happens, not whether it is pressed: a key press and a
/// key release are two variants, and so are a gamepad press and release.
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    Move {
        x: f64,
        y: f64,
    },
    ButtonDown {
        x: f64,
        y: f64,
        button: PointerButton,
    },
    ButtonUp {
        x: f64,
        y: f64,
        button: PointerButton,
    },
    KeyPress {
        key: String,
        modifiers: Modifiers,
    },
    KeyRelease {
        key: String,
        modifiers: Modifiers,
    },
    Text {
        text: String,
    },
    Touch {
        x: f64,
        y: f64,
        phase: TouchPhase,
        finger: u64,
    },
    Scroll {
        dx: f64,
        dy: f64,
        modifiers: Modifiers,
    },
    /// The pointer left the window.
    Leave,
    /// Keep these modifiers down for the frames that follow; all up releases
    /// them.
    Hold {
        modifiers: Modifiers,
    },
    GamepadPress {
        button: String,
    },
    GamepadRelease {
        button: String,
    },
}

/// One `ui.input` batch: the events it carries, capped at
/// [`MAX_INPUT_EVENTS`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputBatch {
    pub events: Vec<InputEvent>,
}

impl InputBatch {
    /// Parse `{events: [...]}`. The first [`MAX_INPUT_EVENTS`] events are
    /// taken, as the reference takes them; a malformed event refuses the whole
    /// batch rather than applying half of it.
    pub fn parse(params: &Value) -> Result<Self, String> {
        let list = params.get("events").and_then(Value::as_array).ok_or_else(|| {
            "`events` required: [{move|down|up: [x, y]} | {touch: [x, y], phase, finger?} | {key, shift?, alt?, cmd?} | {text} | {leave: true}]".to_owned()
        })?;
        let mut events = Vec::new();
        for event in list.iter().take(MAX_INPUT_EVENTS) {
            parse_event(event, &mut events)?;
        }
        Ok(Self { events })
    }

    /// How many events the reference's `{queued}` answer reports.
    pub fn queued(&self) -> usize {
        self.events.len()
    }
}

fn field(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// A `[x, y]` pair, finite.
fn point(value: &Value) -> Option<(f64, f64)> {
    let array = value.as_array()?;
    let x = array.first()?.as_f64()?;
    let y = array.get(1)?.as_f64()?;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

fn button(event: &Value) -> PointerButton {
    if event.get("button").and_then(Value::as_str) == Some("secondary") {
        PointerButton::Secondary
    } else {
        PointerButton::Primary
    }
}

/// What a `pressed` field does: absent is a tap, `true` a press alone and
/// `false` a release alone.
fn phases(event: &Value) -> Result<&'static [bool], String> {
    match event.get("pressed") {
        None | Some(Value::Null) => Ok(&[true, false]),
        Some(Value::Bool(true)) => Ok(&[true]),
        Some(Value::Bool(false)) => Ok(&[false]),
        Some(value) => Err(format!("`pressed` is true or false, not {value}")),
    }
}

/// A controller button as its standard-layout index, its key trigger name
/// (`Gamepad A`) or its short name (`A`), canonicalised to the trigger name.
fn pad_name(value: &Value) -> Option<String> {
    use figcraft_doc::proto::{gamepad_button, GAMEPAD_BUTTONS};
    if let Some(index) = value.as_u64() {
        return usize::try_from(index)
            .ok()
            .and_then(gamepad_button)
            .map(str::to_owned);
    }
    let name = value.as_str()?.trim();
    GAMEPAD_BUTTONS
        .iter()
        .copied()
        .find(|button| {
            button.eq_ignore_ascii_case(name)
                || button
                    .get(8..)
                    .is_some_and(|short| short.eq_ignore_ascii_case(name))
        })
        .map(str::to_owned)
}

fn parse_event(event: &Value, events: &mut Vec<InputEvent>) -> Result<(), String> {
    let modifiers = Modifiers::from_json(event);
    if let Some((x, y)) = event.get("move").and_then(point) {
        events.push(InputEvent::Move { x, y });
    } else if let Some((x, y, button)) = event
        .get("down")
        .and_then(point)
        .map(|(x, y)| (x, y, button(event)))
    {
        events.push(InputEvent::ButtonDown { x, y, button });
    } else if let Some((x, y, button)) = event
        .get("up")
        .and_then(point)
        .map(|(x, y)| (x, y, button(event)))
    {
        events.push(InputEvent::ButtonUp { x, y, button });
    } else if let Some(key) = event.get("key").and_then(Value::as_str) {
        for pressed in phases(event)? {
            let key = key.to_owned();
            if *pressed {
                events.push(InputEvent::KeyPress { key, modifiers });
            } else {
                events.push(InputEvent::KeyRelease { key, modifiers });
            }
        }
    } else if let Some((x, y)) = event.get("touch").and_then(point) {
        let phase = match event.get("phase").and_then(Value::as_str) {
            Some("start") => TouchPhase::Start,
            Some("move") => TouchPhase::Move,
            Some("end") => TouchPhase::End,
            _ => {
                return Err(format!(
                    "a touch needs `phase`: \"start\", \"move\" or \"end\" ({event})"
                ));
            }
        };
        let finger = event.get("finger").and_then(Value::as_u64).unwrap_or(0);
        events.push(InputEvent::Touch {
            x,
            y,
            phase,
            finger,
        });
    } else if let Some(text) = event.get("text").and_then(Value::as_str) {
        events.push(InputEvent::Text {
            text: text.to_owned(),
        });
    } else if let Some((dx, dy)) = event.get("scroll").and_then(point) {
        events.push(InputEvent::Scroll { dx, dy, modifiers });
    } else if let Some(gamepad) = event.get("gamepad") {
        let button = pad_name(gamepad).ok_or_else(|| {
            let names = figcraft_doc::proto::GAMEPAD_BUTTONS.join(", ");
            format!("unknown controller button {gamepad} (an index 0-16 or one of {names})")
        })?;
        for pressed in phases(event)? {
            let button = button.clone();
            if *pressed {
                events.push(InputEvent::GamepadPress { button });
            } else {
                events.push(InputEvent::GamepadRelease { button });
            }
        }
    } else if field(event, "leave") {
        events.push(InputEvent::Leave);
    } else if let Some(hold) = event.get("hold") {
        events.push(InputEvent::Hold {
            modifiers: Modifiers::from_json(hold),
        });
    } else {
        return Err(format!("unknown input event {event}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_defaults_its_missing_fields() {
        let request = Request::from_json(&json!({"id": 7, "method": "ui.inspect"}));
        assert_eq!(request.id, json!(7));
        assert_eq!(request.method, "ui.inspect");
        assert_eq!(request.params, json!({}));

        let bare = Request::from_json(&json!({}));
        assert_eq!(bare.id, Value::Null);
        assert_eq!(bare.method, "");
        assert_eq!(bare.params, json!({}));

        let parsed = Request::parse(r#"{"id":"a","method":"ui.input","params":{"events":[]}}"#);
        assert_eq!(parsed.map(|r| r.id).ok(), Some(json!("a")));
    }

    #[test]
    fn replies_are_the_reference_envelope() {
        assert_eq!(
            Reply::ok(json!(1), json!({"queued": 2})).to_json(),
            json!({"id": 1, "ok": true, "result": {"queued": 2}})
        );
        assert_eq!(
            Reply::error(json!(2), "unknown method `nope`").to_json(),
            json!({"id": 2, "ok": false, "error": "unknown method `nope`"})
        );
        assert_eq!(
            Reply::bad_json("expected value at line 1").to_json(),
            json!({"id": null, "ok": false, "error": "bad JSON: expected value at line 1"})
        );
    }

    #[test]
    fn an_input_batch_parses_every_event_kind() {
        let batch = InputBatch::parse(&json!({"events": [
            {"move": [10, 20]},
            {"down": [10, 20], "button": "secondary"},
            {"up": [11, 21]},
            {"key": "A", "cmd": true},
            {"key": "ArrowLeft", "pressed": true},
            {"text": "hi"},
            {"touch": [5, 6], "phase": "start", "finger": 1},
            {"scroll": [0, -40], "shift": true},
            {"leave": true},
            {"hold": {"alt": true}},
            {"gamepad": 0},
            {"gamepad": "Gamepad B", "pressed": false}
        ]}))
        .unwrap();

        assert_eq!(batch.queued(), 14);
        assert_eq!(batch.events[0], InputEvent::Move { x: 10.0, y: 20.0 });
        assert_eq!(
            batch.events[1],
            InputEvent::ButtonDown {
                x: 10.0,
                y: 20.0,
                button: PointerButton::Secondary
            }
        );
        assert_eq!(
            batch.events[2],
            InputEvent::ButtonUp {
                x: 11.0,
                y: 21.0,
                button: PointerButton::Primary
            }
        );
        assert_eq!(
            batch.events[3],
            InputEvent::KeyPress {
                key: "A".into(),
                modifiers: Modifiers {
                    cmd: true,
                    ..Modifiers::default()
                }
            }
        );
        assert_eq!(
            batch.events[4],
            InputEvent::KeyRelease {
                key: "A".into(),
                modifiers: Modifiers {
                    cmd: true,
                    ..Modifiers::default()
                }
            }
        );
        assert_eq!(
            batch.events[5],
            InputEvent::KeyPress {
                key: "ArrowLeft".into(),
                modifiers: Modifiers::default()
            }
        );
        assert_eq!(batch.events[6], InputEvent::Text { text: "hi".into() });
        assert_eq!(
            batch.events[7],
            InputEvent::Touch {
                x: 5.0,
                y: 6.0,
                phase: TouchPhase::Start,
                finger: 1
            }
        );
        assert_eq!(
            batch.events[8],
            InputEvent::Scroll {
                dx: 0.0,
                dy: -40.0,
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::default()
                }
            }
        );
        assert_eq!(batch.events[9], InputEvent::Leave);
        assert_eq!(
            batch.events[10],
            InputEvent::Hold {
                modifiers: Modifiers {
                    alt: true,
                    ..Modifiers::default()
                }
            }
        );
        assert_eq!(
            batch.events[11],
            InputEvent::GamepadPress {
                button: "Gamepad A".into()
            }
        );
        assert_eq!(
            batch.events[12],
            InputEvent::GamepadRelease {
                button: "Gamepad A".into()
            }
        );
        assert_eq!(
            batch.events[13],
            InputEvent::GamepadRelease {
                button: "Gamepad B".into()
            }
        );
    }

    #[test]
    fn an_input_batch_takes_at_most_256_events() {
        let moves: Vec<Value> = (0..300).map(|i| json!({"move": [i, i]})).collect();
        let batch = InputBatch::parse(&json!({"events": moves})).unwrap();
        assert_eq!(batch.queued(), MAX_INPUT_EVENTS);
        assert_eq!(
            batch.events.last(),
            Some(&InputEvent::Move { x: 255.0, y: 255.0 })
        );
    }

    #[test]
    fn a_malformed_event_refuses_the_batch() {
        assert!(InputBatch::parse(&json!({})).is_err());
        assert!(InputBatch::parse(&json!({"events": [{"touch": [1, 2]}]})).is_err());
        assert!(InputBatch::parse(&json!({"events": [{"gamepad": "nope"}]})).is_err());
        assert!(InputBatch::parse(&json!({"events": [{"wat": 1}]})).is_err());
        assert!(InputBatch::parse(&json!({"events": [{"key": "A", "pressed": "yes"}]})).is_err());
    }
}
