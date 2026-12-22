//! The presenter's sharp detail, rendered off the UI thread: a render of up to the texture cap
//! would hold up the frame it is asked in. The newest request wins: it replaces one still
//! waiting, never queues.
//!
//! Ported from figcraft's `ui-egui/src/present/detail.rs`. The reference wakes egui with
//! `request_repaint_of`; GPUI has no such context, so the worker takes a wake callback and the
//! presenter supplies one. The browser's inline path is deferred with the wasm build.

use std::sync::Arc;

use figcraft_doc::{Document, NodeId};
use figcraft_geom::Rect;
use figcraft_render::Live;
use gpui::RenderImage;

use super::canvas::render_worker::screen_image;

/// What to render: `rect` (page units) of the frame `id` at `scale` pixels a unit, `live.time`
/// seconds into its animated GIFs, with its code shaders reading `live`.
pub struct Ask {
    pub doc: Document,
    pub id: NodeId,
    pub rect: Rect,
    pub scale: f64,
    pub live: Live,
}

/// A detail asked for: its request number, frame, key (see `FrameTex`) and the page area it covers.
#[derive(Clone, Copy, Debug)]
pub struct Asked {
    pub seq: u64,
    pub id: NodeId,
    pub key: (u64, u64, u64),
    pub bounds: Rect,
    /// The text layout generation when it was asked for.
    pub fonts: u64,
}

/// The image for the request numbered `seq`; `None` when it could not be rendered.
pub struct Answer {
    pub seq: u64,
    pub image: Option<Arc<RenderImage>>,
}

fn render(ask: &Ask) -> Option<Arc<RenderImage>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let pix =
            figcraft_render::render_area_at(&ask.doc, &[ask.id], ask.rect, ask.scale, ask.live)?;
        screen_image(&pix, ask.doc.color_profile)
    }))
    .ok()
    .flatten()
}

/// The one request waiting for the worker (a newer one replaces it, so a render slower than the
/// requests holds at most one waiting document), and whether the worker is gone.
#[derive(Default)]
struct Pending {
    next: Option<(u64, Ask)>,
    closed: bool,
}

type Slot = Arc<(std::sync::Mutex<Pending>, std::sync::Condvar)>;

fn lock(slot: &Slot) -> std::sync::MutexGuard<'_, Pending> {
    // A render thread that panicked while holding the lock leaves only an `Option` behind,
    // so the state is still consistent and the presenter keeps working.
    slot.0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub struct DetailWorker {
    submitted: u64,
    /// The newest request whose answer was taken.
    answered: u64,
    slot: Slot,
    rx: std::sync::mpsc::Receiver<Answer>,
}

impl DetailWorker {
    /// Start the worker; `wake` asks the presenter to poll for an answer.
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        Self::with_render(wake, render)
    }

    /// [`DetailWorker::new`] with the render replaced (tests).
    pub fn with_render(
        wake: impl Fn() + Send + 'static,
        render: impl Fn(&Ask) -> Option<Arc<RenderImage>> + Send + 'static,
    ) -> Self {
        let slot = Slot::default();
        let (done, rx) = std::sync::mpsc::channel();
        let asks = slot.clone();
        let spawned = std::thread::Builder::new()
            .name("spool-present-detail".into())
            .stack_size(figcraft_render::RENDER_STACK)
            .spawn(move || loop {
                let (seq, ask) = {
                    let mut pending = lock(&asks);
                    loop {
                        if pending.closed {
                            return;
                        }
                        if let Some(next) = pending.next.take() {
                            break next;
                        }
                        pending = asks
                            .1
                            .wait(pending)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                };
                if done
                    .send(Answer {
                        seq,
                        image: render(&ask),
                    })
                    .is_err()
                {
                    return;
                }
                wake();
            });
        // Without the thread no detail comes: the capped whole-frame texture shows alone.
        if let Err(e) = spawned {
            eprintln!("present detail thread: {e}");
        }
        Self {
            submitted: 0,
            answered: 0,
            slot,
            rx,
        }
    }

    /// Ask for a render; returns the number its [`Answer`] carries.
    #[must_use]
    pub fn submit(&mut self, ask: Ask) -> u64 {
        self.submitted += 1;
        lock(&self.slot).next = Some((self.submitted, ask));
        self.slot.1.notify_one();
        self.submitted
    }

    /// Whether request `seq`'s answer is still to come (as of the last poll).
    #[must_use]
    pub fn waiting(&self, seq: u64) -> bool {
        self.answered < seq
    }

    /// The newest answer finished since the last poll.
    #[must_use]
    pub fn poll(&mut self) -> Option<Answer> {
        let answer = self.rx.try_iter().last();
        self.answered = answer.as_ref().map_or(self.answered, |a| a.seq);
        answer
    }

    /// Block until the newest request is answered (tests), at most a minute; `None` when its
    /// answer was already taken.
    #[cfg(test)]
    pub fn wait(&mut self) -> Option<Answer> {
        if self.answered == self.submitted {
            return None;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while let Ok(a) = self
            .rx
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        {
            if a.seq == self.submitted {
                self.answered = a.seq;
                return Some(a);
            }
        }
        None
    }
}

impl Drop for DetailWorker {
    /// The thread ends after the render it is in, and the request waiting for it is dropped.
    fn drop(&mut self) {
        let mut pending = lock(&self.slot);
        pending.closed = true;
        pending.next = None;
        drop(pending);
        self.slot.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// Requests made while a render is busy wait in one place: the newest replaces the older
    /// ones, which are never rendered.
    #[test]
    fn requests_made_while_a_render_is_busy_keep_only_the_newest() {
        let (started_tx, started) = mpsc::channel();
        let (go, go_rx) = mpsc::channel::<()>();
        let mut worker = DetailWorker::with_render(
            || {},
            move |ask: &Ask| {
                let _ = started_tx.send(ask.live.time);
                let _ = go_rx.recv();
                None
            },
        );
        let doc = Document::new("detail");
        let ask = |time| Ask {
            doc: doc.clone(),
            id: doc.pages[0],
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            scale: 1.0,
            live: Live {
                time,
                pointer: None,
            },
        };
        let _ = worker.submit(ask(1.0));
        assert_eq!(
            started.recv_timeout(Duration::from_secs(60)),
            Ok(1.0),
            "the first render is busy"
        );
        for t in [2.0, 3.0, 4.0] {
            let _ = worker.submit(ask(t));
        }
        assert!(
            lock(&worker.slot)
                .next
                .as_ref()
                .is_some_and(|(seq, a)| *seq == 4 && a.live.time == 4.0),
            "only the newest waits"
        );
        go.send(()).expect("the render is waiting");
        go.send(()).expect("the render is waiting");
        assert_eq!(
            started.recv_timeout(Duration::from_secs(60)),
            Ok(4.0),
            "the newest is rendered next"
        );
        let seqs: Vec<u64> = (0..2)
            .filter_map(|_| worker.rx.recv_timeout(Duration::from_secs(60)).ok())
            .map(|a| a.seq)
            .collect();
        assert_eq!(seqs, [1, 4], "the requests it replaced are never answered");
        assert!(started.try_recv().is_err(), "nor rendered");
    }
}
