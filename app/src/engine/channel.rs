//! The UI side of the control channel: the input queue, its document tag, the
//! per-viewport acknowledgements of `ui.input`, and the reply outbox.
//!
//! The reference is figcraft's `FigApp` fields and `app/control.rs`:
//! `control_input`, `control_input_doc`, `input_acks` and the reply sender.
//! The same rules hold here:
//!
//! - batches for the same document merge into one queue; a batch for another
//!   document cannot merge, so the queued one is dropped and its
//!   acknowledgements fail, for that viewport only;
//! - a document switch never touches another viewport's acknowledgements;
//! - an acknowledgement is only sent once the frame that applied its batch was
//!   presented, so a batch a sizing pass throws away is not acknowledged.
//!
//! This module is state and bookkeeping only: it does not know GPUI, a window
//! or how an event is applied. A viewport is whatever id the shell gives its
//! window; the document tag is the document's stable uid.

use serde_json::Value;

use super::framework::{InputEvent, Reply};

/// The window a batch and its acknowledgements belong to.
///
/// The shell decides what the number is (a window id, a viewport id); the
/// channel only compares them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ViewportId(pub u64);

/// A `ui.input` request waiting to be acknowledged after its batch is applied.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingAck {
    pub viewport: ViewportId,
    pub id: Value,
}

impl PendingAck {
    pub fn new(viewport: ViewportId, id: Value) -> Self {
        Self { viewport, id }
    }
}

/// The control channel's UI-side state.
#[derive(Debug, Default)]
pub struct ControlChannel {
    input: Vec<InputEvent>,
    input_doc: Option<u64>,
    acks: Vec<PendingAck>,
    outbox: Vec<Reply>,
}

impl ControlChannel {
    pub fn new() -> Self {
        Self::default()
    }

    /// The events queued for the next frame.
    pub fn pending_input(&self) -> &[InputEvent] {
        &self.input
    }

    /// The document the queued events belong to.
    pub fn input_doc(&self) -> Option<u64> {
        self.input_doc
    }

    /// Take the queued events for the frame that applies them. The document
    /// tag stays: it is only compared while a queue is non-empty.
    pub fn take_input(&mut self) -> Vec<InputEvent> {
        std::mem::take(&mut self.input)
    }

    /// Queue one `ui.input` batch for `doc`, acknowledging request `id` on
    /// `viewport` after the frame applies it. Returns whether events were
    /// queued; with none the caller answers the request itself.
    ///
    /// Batches for the same document merge. When the queued batch belongs to
    /// another document it is dropped, and only `viewport`'s acknowledgements
    /// fail: another window's batch is still waiting for its own frame.
    pub fn push_control_input(
        &mut self,
        doc: Option<u64>,
        viewport: ViewportId,
        id: Value,
        events: Vec<InputEvent>,
    ) -> bool {
        if events.is_empty() {
            return false;
        }
        if !self.input.is_empty() && self.input_doc != doc {
            self.input.clear();
            self.fail_input_acks(viewport);
        }
        self.input.extend(events);
        self.input_doc = doc;
        self.acks.push(PendingAck::new(viewport, id));
        true
    }

    /// The acknowledgements waiting for `viewport`'s batch; other windows keep
    /// theirs. The caller answers each one once the batch is presented.
    pub fn take_input_acks(&mut self, viewport: ViewportId) -> Vec<PendingAck> {
        let mut mine = Vec::new();
        let mut kept = Vec::with_capacity(self.acks.len());
        for ack in self.acks.drain(..) {
            if ack.viewport == viewport {
                mine.push(ack);
            } else {
                kept.push(ack);
            }
        }
        self.acks = kept;
        mine
    }

    /// Fail `viewport`'s waiting acknowledgements, once, because its document
    /// changed before a frame applied the batch. They go to the outbox with the
    /// reference's error; other viewports are left alone.
    pub fn fail_input_acks(&mut self, viewport: ViewportId) {
        let mut kept = Vec::with_capacity(self.acks.len());
        for ack in self.acks.drain(..) {
            if ack.viewport == viewport {
                self.outbox.push(Reply::error(
                    ack.id,
                    "the document changed before the input could be applied",
                ));
            } else {
                kept.push(ack);
            }
        }
        self.acks = kept;
    }

    /// Put a reply in the outbox, for the connection to write.
    pub fn push_reply(&mut self, reply: Reply) {
        self.outbox.push(reply);
    }

    /// Take the replies waiting to be written to their connections.
    pub fn drain_outbox(&mut self) -> Vec<Reply> {
        std::mem::take(&mut self.outbox)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn viewport(id: u64) -> ViewportId {
        ViewportId(id)
    }

    fn move_to(x: f64) -> InputEvent {
        InputEvent::Move { x, y: 0.0 }
    }

    #[test]
    fn batches_for_the_same_document_merge() {
        let mut channel = ControlChannel::new();
        assert!(channel.push_control_input(Some(1), viewport(1), json!(1), vec![move_to(10.0)]));
        assert!(channel.push_control_input(Some(1), viewport(2), json!(2), vec![move_to(20.0)]));

        assert_eq!(channel.pending_input().len(), 2);
        assert_eq!(channel.input_doc(), Some(1));
        assert_eq!(channel.take_input_acks(viewport(1)).len(), 1);
        assert_eq!(channel.take_input_acks(viewport(2)).len(), 1);
        assert!(channel.drain_outbox().is_empty());
    }

    #[test]
    fn an_empty_batch_queues_nothing() {
        let mut channel = ControlChannel::new();
        assert!(!channel.push_control_input(Some(1), viewport(1), json!(1), Vec::new()));
        assert!(channel.pending_input().is_empty());
        assert!(channel.take_input_acks(viewport(1)).is_empty());
    }

    #[test]
    fn a_document_switch_drops_the_queue_and_fails_only_that_viewport() {
        let mut channel = ControlChannel::new();
        channel.push_control_input(Some(1), viewport(1), json!("a"), vec![move_to(1.0)]);
        channel.push_control_input(Some(1), viewport(2), json!("b"), vec![move_to(2.0)]);

        // A batch for another document cannot merge with the queued one.
        assert!(channel.push_control_input(Some(2), viewport(1), json!("c"), vec![move_to(3.0)]));
        assert_eq!(channel.pending_input().to_vec(), vec![move_to(3.0)]);
        assert_eq!(channel.input_doc(), Some(2));

        let outbox = channel.drain_outbox();
        assert_eq!(outbox.len(), 1);
        assert_eq!(outbox[0].id, json!("a"));
        assert_eq!(
            outbox[0].result,
            Err("the document changed before the input could be applied".into())
        );

        // The other viewport's acknowledgement is untouched.
        let mine = channel.take_input_acks(viewport(2));
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].id, json!("b"));
        // The dropped batch's acknowledgement was failed above; the batch queued
        // after the switch is still waiting for its own.
        let after = channel.take_input_acks(viewport(1));
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, json!("c"));
    }

    #[test]
    fn acknowledgements_partition_by_viewport() {
        let mut channel = ControlChannel::new();
        channel.push_control_input(Some(1), viewport(1), json!(1), vec![move_to(1.0)]);
        channel.push_control_input(Some(1), viewport(2), json!(2), vec![move_to(2.0)]);
        channel.push_control_input(Some(1), viewport(1), json!(3), vec![move_to(3.0)]);

        let first = channel.take_input_acks(viewport(1));
        assert_eq!(
            first.iter().map(|ack| ack.id.clone()).collect::<Vec<_>>(),
            vec![json!(1), json!(3)]
        );

        let second = channel.take_input_acks(viewport(2));
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].id, json!(2));

        assert!(channel.take_input_acks(viewport(1)).is_empty());
    }

    #[test]
    fn taking_the_input_leaves_the_document_tag() {
        let mut channel = ControlChannel::new();
        channel.push_control_input(Some(9), viewport(1), json!(1), vec![move_to(1.0)]);
        assert_eq!(channel.take_input(), vec![move_to(1.0)]);
        assert!(channel.pending_input().is_empty());
        assert_eq!(channel.input_doc(), Some(9));
    }
}
