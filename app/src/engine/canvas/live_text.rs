//! Other people's text carets: while someone types in a text layer of the shared document,
//! their caret and selected characters show on it in their colour, at the glyph positions of
//! your copy of the text, with their name above the caret; when you type in the same layer the
//! tag says so.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/live_text.rs`, which is the specification:
//!
//! | figcraft (egui) | here (GPUI) |
//! |---|---|
//! | `draw` | [`paint`] |
//! | `live::color` | [`PeerColor::of`] |
//! | `live::text_on` | [`text_on`] |
//! | `live::name_tag` | [`LiveTextPainter::tag`] |
//! | `text.chars` clamping | [`caret_index`] |
//!
//! # What this layer draws
//!
//! Everyone else in the session who is typing in a text layer on your page: their selected
//! characters tinted at [`SELECTION_ALPHA`], their caret [`CARET_WIDTH`] wide, and their name in
//! a pill above it in their own colour. A peer's positions count characters of *their* copy of
//! the text (typing syncs when they finish), so every index is kept within the text you have
//! ([`caret_index`], [`selection_range`]).
//!
//! Remote carets don't blink: they draw only when the canvas draws anyway (a presence update
//! wakes it), so an idle session asks for no frames.
//!
//! # What is not here
//!
//! The local caret, selection and IME composition: `canvas.rs::paint_text_edit` draws those.
//! This layer is only the remote presence.
//!
//! # It writes nothing
//!
//! This is a read-only surface: it reads the session's live presence and paints. It runs no
//! command and changes no document, so there is no ownership question to answer -- presence is
//! ephemeral runtime state the collaboration core publishes, and nothing here reaches
//! `lamine.yaml` or the authored source.
use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::figcraft_collab::message::EditingText;
use figcraft_engine::live::{editing_hint, parse_color, Live, Peer};
use figcraft_engine::{Session, ViewState};
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, FontWeight, Hsla, InteractiveElement,
    IntoElement, PaintQuad, ParentElement, PathBuilder, Pixels, Point as GPoint, ShapedLine,
    SharedString, Styled, TextAlign, TextRun, Window,
};

use super::{px_point, TextOnScreen, Viewport};
use crate::theme;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// How strongly someone else's selection tints the characters.
const SELECTION_ALPHA: f32 = 0.25;

/// Width of someone else's caret, in logical points.
const CARET_WIDTH: f32 = 2.0;

/// The gap between a caret's top and the name tag above it.
const TAG_GAP: f32 = 2.0;

/// The size of the tag's text, in points.
const TAG_PT: f32 = 11.0;

/// The tag's line box, as a multiple of the point size.
const TAG_LINE: f32 = 1.2;

/// Padding inside the tag's pill.
const TAG_PAD: GPoint<f32> = point(6.0, 3.0);

/// The corner radius of the tag's pill.
const TAG_RADIUS: f32 = 4.0;

/// The dark ink that reads on a light tag, and the white that reads on a dark one.
const DARK_INK: u32 = 0x1e1e1e;
const LIGHT_INK: u32 = 0xffffff;

/// The luminance above which a fill is light enough for dark ink.
const INK_THRESHOLD: f32 = 170.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// A peer's colour, parsed from the session's `#RRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerColor {
    /// The colour's 8-bit channels.
    pub rgb: (u8, u8, u8),
}

impl PeerColor {
    /// The colour `s` names, or [`theme::tokens_now().accent`] when it isn't `#RRGGBB`.
    pub fn of(s: &str) -> Self {
        let fallback = (
            ((theme::tokens_now().accent >> 16) & 0xff) as u8,
            ((theme::tokens_now().accent >> 8) & 0xff) as u8,
            (theme::tokens_now().accent & 0xff) as u8,
        );
        Self {
            rgb: parse_color(s).unwrap_or(fallback),
        }
    }

    /// The colour as GPUI paints it.
    pub fn fill(self) -> Hsla {
        let (r, g, b) = self.rgb;
        Hsla::from(rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)))
    }

    /// Text that reads on the colour: dark ink on a light fill, white on a dark one.
    pub fn ink(self) -> Hsla {
        text_on(self.rgb)
    }
}

/// Text that reads on `fill`: dark ink when the fill's luminance is above
/// [`INK_THRESHOLD`], white otherwise. The weights are the eye's: green carries most of a
/// colour's brightness, blue the least.
pub fn text_on(fill: (u8, u8, u8)) -> Hsla {
    let (r, g, b) = fill;
    let luminance = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    if luminance > INK_THRESHOLD {
        Hsla::from(rgb(DARK_INK))
    } else {
        Hsla::from(rgb(LIGHT_INK))
    }
}

/// A peer's character index kept within the text you have: their positions count characters
/// of their copy, which may be ahead of yours until their typing syncs.
pub fn caret_index(index: usize, chars: usize) -> usize {
    index.min(chars)
}

/// The selected characters, clamped to the text you have and ordered; `None` when nothing is
/// selected after clamping.
pub fn selection_range(selection: Option<(usize, usize)>, chars: usize) -> Option<(usize, usize)> {
    let (a, b) = selection?;
    let (a, b) = (caret_index(a.min(b), chars), caret_index(a.max(b), chars));
    (a < b).then_some((a, b))
}

/// What the tag above a peer's caret says: their name, or while you type in the same layer,
/// that they are editing this text.
pub fn tag_label(name: &str, mine: Option<NodeId>, theirs: NodeId) -> String {
    if mine == Some(theirs) {
        editing_hint(&[name]).unwrap_or_default()
    } else {
        name.to_owned()
    }
}

/// A peer typing in a text layer: who, and where their caret and selection are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Editor<'a> {
    /// The peer in the session.
    pub peer: &'a Peer,
    /// Their editing presence.
    pub editing: &'a EditingText,
}

/// The peers typing in a text layer on `page`, in peer id order: their peer entry and editing
/// presence. A presence with no peer, no editing text, or a layer that isn't a text layer on
/// `page` is left out.
pub fn editors<'a>(doc: &Document, live: &'a Live, page: NodeId) -> Vec<Editor<'a>> {
    live.presence
        .iter()
        .filter_map(|(id, presence)| {
            let peer = live.peers.get(id)?;
            let editing = presence.editing_text.as_deref()?;
            let text = matches!(
                doc.node(editing.node).map(|n| &n.kind),
                Some(NodeKind::Text(_))
            );
            (text && doc.page_of(editing.node) == Some(page)).then_some(Editor { peer, editing })
        })
        .collect()
}

/// How many characters text layer `id` has, or `None` when it isn't a text layer.
fn text_chars(doc: &Document, id: NodeId) -> Option<usize> {
    match doc.node(id).map(|n| &n.kind) {
        Some(NodeKind::Text(t)) => Some(t.char_count()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The live text painter: window points in, GPUI primitives out.
struct LiveTextPainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
    view: ViewState,
    viewport: Viewport,
}

impl LiveTextPainter<'_> {
    /// A line through two window points.
    fn line(&mut self, a: GPoint<f32>, b: GPoint<f32>, width: f32, colour: Hsla) {
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(px_point(a));
        path.line_to(px_point(b));
        if let Ok(p) = path.build() {
            self.window.paint_path(p, colour);
        }
    }

    /// A filled polygon.
    fn fill(&mut self, pts: &[GPoint<f32>], colour: Hsla) {
        if pts.len() < 3 {
            return;
        }
        let pixels: Vec<GPoint<Pixels>> = pts.iter().map(|p| px_point(*p)).collect();
        let mut path = PathBuilder::fill();
        path.add_polygon(&pixels, true);
        if let Ok(p) = path.build() {
            self.window.paint_path(p, colour);
        }
    }

    /// A rounded rectangle in `fill`.
    fn fill_radii(&mut self, bounds: Bounds<Pixels>, radius: f32, fill: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(radius)),
            background: fill.into(),
            border_widths: Default::default(),
            border_color: fill.alpha(0.0),
            border_style: Default::default(),
        });
    }

    /// A tag's text, laid out at the tag size in semibold.
    fn shape(&self, text: &str, ink: Hsla) -> ShapedLine {
        let mut font = self.window.text_style().font();
        font.weight = FontWeight::SEMIBOLD;
        let run = TextRun {
            len: text.len(),
            font,
            color: ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(TAG_PT),
            &[run],
            None,
        )
    }

    /// A name tag in the peer's colour, its bottom-left corner at `anchor`.
    fn tag(&mut self, anchor: GPoint<f32>, label: &str, colour: PeerColor) {
        let line = self.shape(label, colour.ink());
        let width = f32::from(line.width()) + TAG_PAD.x * 2.0;
        let height = TAG_PT * TAG_LINE + TAG_PAD.y * 2.0;
        let bounds = Bounds::new(
            point(px(anchor.x), px(anchor.y - height)),
            size(px(width), px(height)),
        );
        self.fill_radii(bounds, TAG_RADIUS, colour.fill());
        let _ = line.paint(
            bounds.origin + point(px(TAG_PAD.x), px(TAG_PAD.y)),
            px(TAG_PT * TAG_LINE),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// Someone else's selection, caret and name tag in a text layer.
    fn draw(&mut self, peer: &PeerText, mine: Option<NodeId>) {
        let fill = peer.colour.fill();
        if let Some((a, b)) = peer.selection {
            for q in peer.text.selection(&self.view, self.viewport, a, b) {
                self.fill(&q, fill.alpha(SELECTION_ALPHA));
            }
        }
        let [top, bottom] = peer
            .text
            .caret(&self.view, self.viewport, peer.caret, self.view.zoom);
        self.line(top, bottom, CARET_WIDTH, fill);
        let label = tag_label(&peer.name, mine, peer.node);
        let anchor = point(
            top.x.min(bottom.x) - CARET_WIDTH / 2.0,
            top.y.min(bottom.y) - TAG_GAP,
        );
        self.tag(anchor, &label, peer.colour);
    }
}

/// One peer's caret and selection, with the text it is placed in.
struct PeerText {
    /// The peer's name, as the tag shows it.
    name: String,
    /// The peer's colour.
    colour: PeerColor,
    /// The layer they are typing in.
    node: NodeId,
    /// Their caret, kept within the text you have.
    caret: usize,
    /// Their selected characters, kept within the text you have.
    selection: Option<(usize, usize)>,
    /// The text's layout, where the caret and selection are placed.
    text: TextOnScreen,
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the live text layer remembers between frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveTextState {
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
}

impl Default for LiveTextState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
        }
    }
}

/// What the layer reads from the session in one go, before letting go of it.
struct Read {
    /// The camera.
    view: ViewState,
    /// The local text layer being edited, if any: a peer typing in it gets the shared tag.
    mine: Option<NodeId>,
    /// Everyone else typing in a text layer on this page.
    peers: Vec<PeerText>,
}

/// The session's live text presence, read once. The engine is not borrowed while GPUI draws.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    if !session.live_shared() {
        return None;
    }
    let live = session.live();
    if live.presence.is_empty() {
        return None;
    }
    let peers: Vec<PeerText> = editors(&ds.doc, live, ds.page)
        .into_iter()
        .filter_map(|e| {
            let text = TextOnScreen::of(&ds.doc, e.editing.node)?;
            let chars = text_chars(&ds.doc, e.editing.node)?;
            Some(PeerText {
                name: e.peer.name.clone(),
                colour: PeerColor::of(&e.peer.color),
                node: e.editing.node,
                caret: caret_index(e.editing.caret, chars),
                selection: selection_range(e.editing.selection, chars),
                text,
            })
        })
        .collect();
    if peers.is_empty() {
        return None;
    }
    Some(Read {
        view: ds.view.clone(),
        mine: ds.text_edit.as_ref().map(|t| t.id),
        peers,
    })
}

/// The live text layer: other people's carets, selections and names over the canvas.
///
/// A plain element rather than an entity, and that is the whole design: it is mounted over the
/// canvas, and it must be drawn again whenever the canvas is (a pan moves every caret on it), so
/// it must not be cached the way an entity's element is. The state it remembers between frames
/// therefore lives in a cell the canvas owns.
pub struct LiveTextLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// Where the canvas is.
    state: Rc<RefCell<LiveTextState>>,
}

impl LiveTextLayer {
    /// A layer over the canvas.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self::with_state(session, Rc::new(RefCell::new(LiveTextState::default())))
    }

    /// A layer over the canvas with a state the canvas already owns.
    pub fn with_state(session: Rc<RefCell<Session>>, state: Rc<RefCell<LiveTextState>>) -> Self {
        Self { session, state }
    }

    /// The layer's state, for a canvas that owns it.
    pub fn state(&self) -> Rc<RefCell<LiveTextState>> {
        Rc::clone(&self.state)
    }

    /// The layer's element: the remote carets, drawn over the canvas.
    pub fn element(self) -> impl IntoElement {
        let prepaint_state = Rc::clone(&self.state);
        let paint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        div()
            .id("live-text-layer")
            .debug_selector(|| "live-text-layer".to_string())
            .absolute()
            .size_full()
            .child(
                canvas(
                    move |bounds, _window, _app| {
                        prepaint_state.borrow_mut().viewport = Viewport::new(bounds);
                        bounds
                    },
                    move |_bounds, _prepainted, window, app| {
                        paint(&paint_session, &paint_state, window, app);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Draw everyone else's carets, selections and name tags in this page's text layers.
fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<LiveTextState>>,
    window: &mut Window,
    app: &mut App,
) {
    let viewport = state.borrow().viewport;
    let Some(r) = read(session) else { return };
    let mut painter = LiveTextPainter {
        window,
        app,
        view: r.view,
        viewport,
    };
    for peer in &r.peers {
        painter.draw(peer, r.mine);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::{Shared, TextData};
    use figcraft_engine::figcraft_collab::message::Presence;
    use figcraft_engine::live::Live;
    use gpui::{Context, Render, TestAppContext};

    /// The theme's accent, as the fallback colour's channels.
    fn accent() -> (u8, u8, u8) {
        (
            ((theme::tokens_now().accent >> 16) & 0xff) as u8,
            ((theme::tokens_now().accent >> 8) & 0xff) as u8,
            (theme::tokens_now().accent & 0xff) as u8,
        )
    }

    /// A peer in the session.
    fn peer(id: u32, name: &str, color: &str) -> Peer {
        Peer {
            client_id: id,
            name: name.to_owned(),
            color: color.to_owned(),
        }
    }

    /// A presence typing in `node`.
    fn editing(node: NodeId, caret: usize, selection: Option<(usize, usize)>) -> Presence {
        Presence {
            editing_text: Some(Box::new(EditingText {
                node,
                caret,
                selection,
            })),
            ..Presence::default()
        }
    }

    // --- colours -----------------------------------------------------------

    #[test]
    fn a_peers_colour_is_parsed_or_falls_back_to_the_accent() {
        assert_eq!(PeerColor::of("#0D99FF").rgb, (0x0d, 0x99, 0xff));
        assert_eq!(PeerColor::of("#ffffff").rgb, (255, 255, 255));
        for bad in ["", "0D99FF", "#12345", "#1234567", "#zzzzzz", "blue"] {
            assert_eq!(PeerColor::of(bad).rgb, accent(), "{bad:?}");
        }
    }

    #[test]
    fn the_tag_ink_flips_on_a_light_fill() {
        let white = Hsla::from(rgb(LIGHT_INK));
        let dark = Hsla::from(rgb(DARK_INK));
        assert_eq!(text_on((0, 0, 0)), white, "white reads on black");
        assert_eq!(text_on((13, 153, 255)), white, "the first person's blue");
        assert_eq!(text_on((255, 255, 255)), dark, "dark ink on white");
        assert_eq!(text_on((255, 224, 102)), dark, "and on a light yellow");
        assert_eq!(text_on((169, 169, 169)), white, "below the threshold");
        assert_eq!(text_on((171, 171, 171)), dark, "above it");
        assert_eq!(PeerColor::of("#0D99FF").ink(), white);
        assert_eq!(PeerColor::of("#ffffff").ink(), dark);
    }

    // --- positions ---------------------------------------------------------

    #[test]
    fn a_position_past_the_text_stays_within_it() {
        assert_eq!(caret_index(0, 5), 0);
        assert_eq!(caret_index(3, 5), 3);
        assert_eq!(caret_index(5, 5), 5);
        assert_eq!(caret_index(9, 5), 5);
        assert_eq!(caret_index(9, 0), 0);
    }

    #[test]
    fn a_selection_is_clamped_and_ordered() {
        assert_eq!(selection_range(None, 5), None);
        assert_eq!(selection_range(Some((2, 4)), 5), Some((2, 4)));
        assert_eq!(selection_range(Some((4, 2)), 5), Some((2, 4)), "ordered");
        assert_eq!(selection_range(Some((2, 9)), 5), Some((2, 5)), "clamped");
        assert_eq!(selection_range(Some((7, 9)), 5), None, "nothing left");
        assert_eq!(selection_range(Some((3, 3)), 5), None, "empty");
    }

    // --- who is typing -----------------------------------------------------

    /// A text layer on `page`.
    fn text_layer(doc: &mut Document, page: NodeId, characters: &str) -> NodeId {
        doc.create(
            page,
            NodeKind::Text(Shared::new(TextData {
                characters: characters.to_owned(),
                ..TextData::default()
            })),
            "Text",
            0.0,
            0.0,
            200.0,
            40.0,
        )
        .expect("a text layer can be created")
    }

    /// A document with a text layer and a rectangle on its first page, and a text layer on a
    /// second page.
    fn document() -> (Document, NodeId, NodeId, NodeId, NodeId) {
        let mut doc = Document::new("live-text");
        let page = doc.first_page().expect("a new document has a page");
        let text = text_layer(&mut doc, page, "Hello");
        let rect = doc
            .create(page, NodeKind::Rectangle, "Rect", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle can be created");
        let other = doc.add_page("Other");
        let elsewhere = text_layer(&mut doc, other, "Elsewhere");
        (doc, page, text, rect, elsewhere)
    }

    #[test]
    fn editors_keep_only_peers_typing_in_a_text_layer_on_your_page() {
        let (doc, page, text, rect, elsewhere) = document();
        let mut live = Live::default();
        // Typing in the page's text layer: kept.
        live.peers.insert(1, peer(1, "Hana", "#0D99FF"));
        live.presence.insert(1, editing(text, 2, Some((1, 3))));
        // In the session, but not typing.
        live.peers.insert(2, peer(2, "Ada", "#14AE5C"));
        // Typing, but not in the session's peer list.
        live.presence.insert(3, editing(text, 0, None));
        // Typing on another page.
        live.peers.insert(4, peer(4, "Sol", "#F24822"));
        live.presence.insert(4, editing(elsewhere, 0, None));
        // Editing something that isn't a text layer.
        live.peers.insert(5, peer(5, "Kit", "#9747FF"));
        live.presence.insert(5, editing(rect, 0, None));

        let kept = editors(&doc, &live, page);
        let ids: Vec<u32> = kept.iter().map(|e| e.peer.client_id).collect();
        assert_eq!(ids, vec![1], "only the peer typing in the page's text");
        assert_eq!(kept[0].editing.caret, 2);
        assert_eq!(kept[0].editing.selection, Some((1, 3)));
    }

    #[test]
    fn the_tag_names_the_peer_or_says_they_edit_with_you() {
        let node = NodeId(7);
        assert_eq!(tag_label("Hana", None, node), "Hana");
        assert_eq!(tag_label("Hana", Some(NodeId(8)), node), "Hana");
        assert_eq!(
            tag_label("Hana", Some(node), node),
            "Hana is editing this text"
        );
    }

    // --- the layer ---------------------------------------------------------

    /// The window the layer is drawn in.
    const WINDOW: (f32, f32) = (1200.0, 900.0);

    /// A session with one page and nothing on it.
    fn session() -> Rc<RefCell<Session>> {
        Rc::new(RefCell::new(Session::with_document(Document::new(
            "Project",
        ))))
    }

    /// The live text layer on its own, in a window.
    struct LayerView {
        session: Rc<RefCell<Session>>,
        state: Rc<RefCell<LiveTextState>>,
    }

    impl Render for LayerView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            // A size of its own, so the layer's bounds are the ones the test says they are.
            div().w(px(WINDOW.0)).h(px(WINDOW.1)).child(
                LiveTextLayer::with_state(self.session.clone(), self.state.clone()).element(),
            )
        }
    }

    #[gpui::test]
    fn the_layer_is_drawn_in_the_window(cx: &mut TestAppContext) {
        let state = Rc::new(RefCell::new(LiveTextState::default()));
        let session = session();
        let (view, window) = crate::engine::ui::test_window(cx, {
            let session = session.clone();
            let state = state.clone();
            move |_, _| LayerView {
                session: session.clone(),
                state: state.clone(),
            }
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(WINDOW.0), px(WINDOW.1)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        let bounds = window
            .debug_bounds("live-text-layer")
            .expect("the live text layer is laid out");
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            WINDOW,
            "the layer fills the window it is drawn in"
        );
        assert_eq!(
            state.borrow().viewport,
            Viewport::new(bounds),
            "and it knows where the canvas is"
        );
    }
}
