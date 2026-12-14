//! Notifications: every message the app showed at the bottom of the window, kept for the
//! session so one missed while it showed can be read again.
//!
//! Ported from figcraft's `ui-egui/src/notices.rs`. The list and its state are here; the bell
//! that opens it is not drawn yet (the reference's popover host has no Spool counterpart).

use std::collections::VecDeque;

use serde_json::{json, Value};

/// The oldest messages go past this many.
pub const KEEP: usize = 200;

/// One message and when it was shown (Unix seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: String,
    pub at: u64,
    pub read: bool,
}

/// The session's messages, oldest first, and whether the list is open.
#[derive(Debug, Default)]
pub struct Notices {
    list: VecDeque<Notice>,
    open: bool,
}

impl Notices {
    /// The empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep `text`, shown at `at`. The same message again (a retry, a repeated click) moves its
    /// entry to the top instead of filling the list with copies.
    pub fn push(&mut self, text: &str, at: u64) {
        if let Some(index) = self.list.iter().position(|notice| notice.text == text) {
            self.list.remove(index);
        } else if self.list.len() == KEEP {
            self.list.pop_front();
        }
        self.list.push_back(Notice {
            text: text.to_owned(),
            at,
            read: false,
        });
    }

    /// How many are unread.
    pub fn unread(&self) -> usize {
        self.list.iter().filter(|notice| !notice.read).count()
    }

    /// Whether the list is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open or close the list; closing it (also when it was closed) marks every message read.
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
        if !open {
            self.list.iter_mut().for_each(|notice| notice.read = true);
        }
    }

    /// Throw every message away.
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The messages, newest first, for the list.
    pub fn recent(&self) -> impl Iterator<Item = &Notice> {
        self.list.iter().rev()
    }

    /// The control channel's view (`ui.inspect` → `notices`), newest first.
    pub fn inspect(&self) -> Value {
        let items: Vec<Value> = self
            .list
            .iter()
            .rev()
            .map(|notice| json!({"text": notice.text, "at": notice.at, "read": notice.read}))
            .collect();
        json!({"open": self.is_open(), "unread": self.unread(), "items": items})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_message_moves_to_the_top() {
        let mut notices = Notices::new();
        notices.push("Saved", 1);
        notices.push("Nothing to save", 2);
        notices.push("Saved", 3);
        let items = notices.inspect()["items"].clone();
        let items = items.as_array().cloned().unwrap_or_default();
        assert_eq!(items.len(), 2, "one entry per message");
        assert_eq!(items[0]["text"], json!("Saved"), "the newest first");
        assert_eq!(items[0]["at"], json!(3), "with its new time");
    }

    #[test]
    fn the_oldest_go_past_the_cap() {
        let mut notices = Notices::new();
        for at in 0..(KEEP as u64 + 5) {
            notices.push(&format!("message {at}"), at);
        }
        let items = notices.inspect()["items"].clone();
        let items = items.as_array().cloned().unwrap_or_default();
        assert_eq!(items.len(), KEEP);
        assert_eq!(items[0]["text"], json!(format!("message {}", KEEP + 4)));
        assert_eq!(items[KEEP - 1]["text"], json!("message 5"));
    }

    #[test]
    fn closing_the_list_marks_everything_read() {
        let mut notices = Notices::new();
        notices.push("one", 1);
        notices.push("two", 2);
        assert_eq!(notices.unread(), 2);
        assert!(!notices.is_open());
        notices.set_open(true);
        assert!(notices.is_open());
        assert_eq!(notices.unread(), 2, "opening reads nothing");
        notices.set_open(false);
        assert_eq!(notices.unread(), 0, "closing reads them");
        assert_eq!(notices.inspect()["unread"], json!(0));
    }
}
