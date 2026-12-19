//! The text-buffer grammar every typed field in the Inspector shares.
//!
//! A field being typed into is the same small machine everywhere: a buffer, a
//! caret, a selection that makes the first keystroke replace what was there,
//! Backspace that deletes the selection before it edits a character, and Enter
//! and Escape that mean whatever the surface that owns the field says they
//! mean. [`TextDraft`] is that machine, once.
//!
//! It deliberately does not decide what Enter and Escape *do*. A commit is not
//! a buffer operation: a rename commits a name, a search commits a filter, and
//! a colour field parses a colour. So the grammar reports [`KeyOutcome`] and
//! the caller turns the outcome into its own change.

/// What one keystroke did to a [`TextDraft`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    /// The key edited the buffer: the draft is still open.
    Consumed,
    /// Enter: the caller decides what the text means.
    Commit,
    /// Escape: the caller decides whether to give the draft up.
    Cancel,
    /// The key is not the draft's: the caller may answer it some other way.
    Ignored,
}

/// A one-line text buffer with a caret and a selection.
///
/// The caret is a *character* index, not a byte index: the buffer is UTF-8 and
/// a caret that counted bytes would land inside a character. The selection is
/// the whole buffer or nothing, which is the only selection a field opened from
/// a click or a rename needs: the value arrives selected, so the first key
/// replaces it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextDraft {
    /// The text as typed.
    text: String,
    /// The caret, as a character index into `text`.
    caret: usize,
    /// The whole text is selected: the next keystroke replaces it.
    select_all: bool,
}

impl TextDraft {
    /// A draft over `text`, with the caret at the end and nothing selected.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let caret = text.chars().count();
        Self {
            text,
            caret,
            select_all: false,
        }
    }

    /// A draft over `text` with the whole text selected: the next keystroke
    /// replaces it. What a field opened from a click or a rename wants.
    pub fn selected(text: impl Into<String>) -> Self {
        let mut draft = Self::new(text);
        draft.select_all = true;
        draft
    }

    /// The text as typed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The caret, as a character index.
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Whether the whole text is selected.
    pub fn is_all_selected(&self) -> bool {
        self.select_all
    }

    /// Replace the text and put the caret at its end, unselected.
    ///
    /// For a caller that computes a new value rather than typing one, such as a
    /// number field nudged by an arrow: the result is what the user reads, and
    /// the next keystroke appends to it rather than replacing it.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.chars().count();
        self.select_all = false;
    }

    /// Select the whole text.
    pub fn select_all(&mut self) {
        self.select_all = true;
    }

    /// Insert typed text at the caret, replacing the selection if there is one.
    pub fn insert(&mut self, typed: &str) {
        self.replace_selection();
        let at = self.byte_at(self.caret);
        self.text.insert_str(at, typed);
        self.caret += typed.chars().count();
    }

    /// Delete the character before the caret, or the selection.
    pub fn backspace(&mut self) {
        if self.select_all {
            self.replace_selection();
            return;
        }
        if self.caret == 0 {
            return;
        }
        let at = self.byte_at(self.caret - 1);
        self.text.remove(at);
        self.caret -= 1;
    }

    /// Delete the character at the caret, or the selection.
    pub fn delete(&mut self) {
        if self.select_all {
            self.replace_selection();
            return;
        }
        let at = self.byte_at(self.caret);
        if at < self.text.len() {
            self.text.remove(at);
        }
    }

    /// Move the caret one character left, dropping the selection.
    pub fn left(&mut self) {
        self.select_all = false;
        self.caret = self.caret.saturating_sub(1);
    }

    /// Move the caret one character right, dropping the selection.
    pub fn right(&mut self) {
        self.select_all = false;
        self.caret = (self.caret + 1).min(self.text.chars().count());
    }

    /// Move the caret to the start, dropping the selection.
    pub fn home(&mut self) {
        self.select_all = false;
        self.caret = 0;
    }

    /// Move the caret to the end, dropping the selection.
    pub fn end(&mut self) {
        self.select_all = false;
        self.caret = self.text.chars().count();
    }

    /// Commit: give the text back and close the draft.
    ///
    /// The draft is left empty and unselected, so a field that is committed and
    /// then drawn again shows nothing rather than stale text.
    pub fn take(&mut self) -> String {
        self.caret = 0;
        self.select_all = false;
        std::mem::take(&mut self.text)
    }

    /// Abandon: close the draft and drop what was typed.
    pub fn cancel(&mut self) {
        self.caret = 0;
        self.select_all = false;
        self.text.clear();
    }

    /// One keystroke of the full one-line grammar.
    ///
    /// Enter and Escape are reported, not acted on: what a commit means is the
    /// caller's, and so is whether Escape closes the field or belongs to the
    /// editor's Escape ladder. Up and Down are not the draft's: a one-line
    /// buffer has nowhere to go.
    pub fn handle_key(&mut self, key: &str) -> KeyOutcome {
        match key {
            "enter" | "return" => KeyOutcome::Commit,
            "escape" => KeyOutcome::Cancel,
            "backspace" => {
                self.backspace();
                KeyOutcome::Consumed
            }
            "delete" => {
                self.delete();
                KeyOutcome::Consumed
            }
            "left" => {
                self.left();
                KeyOutcome::Consumed
            }
            "right" => {
                self.right();
                KeyOutcome::Consumed
            }
            "home" => {
                self.home();
                KeyOutcome::Consumed
            }
            "end" => {
                self.end();
                KeyOutcome::Consumed
            }
            "up" | "down" => KeyOutcome::Ignored,
            other if other.chars().count() == 1 => {
                self.insert(other);
                KeyOutcome::Consumed
            }
            _ => KeyOutcome::Ignored,
        }
    }

    /// One keystroke of a field that has no caret.
    ///
    /// The field still keeps a caret internally, at the end of the text, but
    /// there is nothing on screen that shows it and nothing that should move
    /// it: Left, Right, Home, End and Delete are swallowed rather than applied,
    /// so a field that never showed a caret cannot start editing in the middle
    /// of its text after an arrow key.
    pub fn handle_field_key(&mut self, key: &str) -> KeyOutcome {
        match key {
            "up" | "down" | "left" | "right" | "home" | "end" | "delete" => KeyOutcome::Ignored,
            _ => self.handle_key(key),
        }
    }

    /// One keystroke into a buffer that is stored somewhere else.
    ///
    /// The panels keep their own draft structs, with their field, their target
    /// and their text. This lets their buffer and selection go through the one
    /// grammar without moving them into a [`TextDraft`]: the draft is a
    /// temporary view over the text, with the caret at the end, and the field
    /// grammar never moves it, so the caret cannot outlive the key.
    pub fn edit(text: &mut String, select_all: &mut bool, key: &str) -> KeyOutcome {
        let mut draft = Self {
            caret: text.chars().count(),
            text: std::mem::take(text),
            select_all: std::mem::take(select_all),
        };
        let outcome = draft.handle_field_key(key);
        *text = draft.text;
        *select_all = draft.select_all;
        outcome
    }

    /// Replace the selection with nothing, if there is one.
    fn replace_selection(&mut self) {
        if !self.select_all {
            return;
        }
        self.select_all = false;
        self.text.clear();
        self.caret = 0;
    }

    /// The byte index a character caret points at.
    fn byte_at(&self, caret: usize) -> usize {
        self.text
            .char_indices()
            .nth(caret)
            .map(|(byte, _)| byte)
            .unwrap_or(self.text.len())
    }
}

#[cfg(test)]
mod tests {
    use super::{KeyOutcome, TextDraft};

    #[test]
    fn typing_replaces_the_selection_and_then_appends() {
        let mut draft = TextDraft::selected("120");
        assert_eq!(draft.handle_key("5"), KeyOutcome::Consumed);
        assert_eq!(draft.text(), "5");
        for key in ["0", ".", "5"] {
            draft.handle_key(key);
        }
        assert_eq!(draft.text(), "50.5", "only the first key replaced");
    }

    #[test]
    fn backspace_deletes_the_selection_first() {
        let mut draft = TextDraft::selected("120");
        draft.backspace();
        assert_eq!(draft.text(), "");
        assert!(!draft.is_all_selected());
        draft.insert("7");
        draft.backspace();
        assert_eq!(draft.text(), "");
    }

    #[test]
    fn delete_removes_the_character_at_the_caret() {
        let mut draft = TextDraft::new("abc");
        draft.home();
        draft.delete();
        assert_eq!(draft.text(), "bc");
        draft.delete();
        assert_eq!(draft.text(), "c");
        draft.end();
        draft.delete();
        assert_eq!(draft.text(), "c", "there is nothing after the caret");
    }

    #[test]
    fn delete_clears_a_selection() {
        let mut draft = TextDraft::selected("abc");
        draft.delete();
        assert_eq!(draft.text(), "");
        assert!(!draft.is_all_selected());
    }

    #[test]
    fn the_arrows_move_the_caret_and_drop_the_selection() {
        let mut draft = TextDraft::selected("abc");
        draft.left();
        assert_eq!(draft.caret(), 2);
        assert!(!draft.is_all_selected());
        draft.right();
        assert_eq!(draft.caret(), 3);
        draft.right();
        assert_eq!(draft.caret(), 3, "the caret stops at the end");
        draft.left();
        draft.left();
        draft.left();
        draft.left();
        assert_eq!(draft.caret(), 0, "and at the start");
    }

    #[test]
    fn home_and_end_go_to_the_edges() {
        let mut draft = TextDraft::new("abc");
        draft.home();
        assert_eq!(draft.caret(), 0);
        draft.end();
        assert_eq!(draft.caret(), 3);
    }

    #[test]
    fn inserting_in_the_middle_keeps_the_caret_with_the_text() {
        let mut draft = TextDraft::new("ac");
        draft.left();
        draft.insert("b");
        assert_eq!(draft.text(), "abc");
        assert_eq!(draft.caret(), 2, "the caret is after what was typed");
        draft.backspace();
        assert_eq!(draft.text(), "ac");
        assert_eq!(draft.caret(), 1);
    }

    #[test]
    fn a_multibyte_character_is_one_caret_step() {
        let mut draft = TextDraft::new("héllo");
        assert_eq!(draft.caret(), 5);
        // Three steps to sit just after the `é`: it is ONE character, though
        // it is two bytes.
        draft.left();
        draft.left();
        draft.left();
        draft.backspace();
        assert_eq!(draft.text(), "hllo");
        draft.home();
        draft.delete();
        assert_eq!(draft.text(), "llo");
    }

    #[test]
    fn enter_and_escape_are_outcomes_not_edits() {
        let mut draft = TextDraft::selected("12");
        assert_eq!(draft.handle_key("enter"), KeyOutcome::Commit);
        assert_eq!(draft.text(), "12", "the caller decides what Enter means");
        assert_eq!(draft.handle_key("escape"), KeyOutcome::Cancel);
        assert_eq!(draft.text(), "12", "and whether Escape gives it up");
    }

    #[test]
    fn a_modifier_combination_is_not_a_character() {
        let mut draft = TextDraft::new("");
        for key in ["cmd-d", "cmd-shift-z", "tab", "space"] {
            assert_eq!(draft.handle_key(key), KeyOutcome::Ignored);
        }
        assert_eq!(draft.text(), "", "no shortcut leaked into the buffer");
    }

    #[test]
    fn a_field_without_a_caret_swallows_the_keys_that_would_move_one() {
        let mut draft = TextDraft::selected("abc");
        for key in ["left", "right", "home", "end", "up", "down", "delete"] {
            assert_eq!(draft.handle_field_key(key), KeyOutcome::Ignored);
            assert_eq!(draft.text(), "abc", "{key} edited a field with no caret");
            assert!(draft.is_all_selected(), "{key} dropped the selection");
        }
        assert_eq!(draft.handle_field_key("backspace"), KeyOutcome::Consumed);
        assert_eq!(draft.text(), "");
    }

    #[test]
    fn take_commits_and_cancel_abandons() {
        let mut draft = TextDraft::selected("name");
        assert_eq!(draft.take(), "name");
        assert_eq!(draft.text(), "");
        assert!(!draft.is_all_selected());

        let mut draft = TextDraft::selected("name");
        draft.cancel();
        assert_eq!(draft.text(), "");
        assert_eq!(draft.caret(), 0);
        assert!(!draft.is_all_selected());
    }

    #[test]
    fn edit_writes_a_buffer_that_lives_somewhere_else_back() {
        let mut text = "120".to_owned();
        let mut select_all = true;
        assert_eq!(
            TextDraft::edit(&mut text, &mut select_all, "5"),
            KeyOutcome::Consumed
        );
        assert_eq!(text, "5");
        assert!(!select_all);
        assert_eq!(
            TextDraft::edit(&mut text, &mut select_all, "left"),
            KeyOutcome::Ignored
        );
        assert_eq!(text, "5", "the field has no caret to move");
        assert_eq!(
            TextDraft::edit(&mut text, &mut select_all, "enter"),
            KeyOutcome::Commit
        );
        assert_eq!(text, "5", "a commit is the caller's to make");
    }

    #[test]
    fn set_text_puts_the_caret_at_the_end_and_drops_the_selection() {
        let mut draft = TextDraft::selected("old");
        draft.set_text("new");
        assert_eq!(draft.text(), "new");
        assert_eq!(draft.caret(), 3);
        assert!(!draft.is_all_selected());
    }
}
