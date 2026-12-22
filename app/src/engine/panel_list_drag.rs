//! List drag: reordering a list's rows by dragging them.
//!
//! Ported from figcraft's `ui-egui/src/panels/list_drag.rs`, which is the specification: a row
//! is dragged by its grip (the strip left of its fields), or by its whole row for a list like
//! the pages list; while dragging, a line shows where the item will land and its label follows
//! the pointer; dropping moves it with one command, so one undo step. A list may show the
//! model's last item first (the Design panel's fills, strokes, effects and grids) or in model
//! order (pages, an interaction's actions).
//!
//! # The port
//!
//! egui is immediate mode: the reference builds a `ListDrag` each frame around a `Ui`, keeps the
//! dragging index in `Ui`'s temp data, and paints from `finish` through a painter. GPUI is
//! retained mode, so the same behaviour is split into the state a panel keeps, the pointer
//! facts it reads once a frame, and the values it draws:
//!
//! | figcraft (egui) | here (GPUI) |
//! |---|---|
//! | `ListDrag::new` / `in_order` (`reversed: bool`) | [`ListDrag::new`] / [`ListDrag::in_order`] over [`ListOrder`] |
//! | the dragging index in `ui.data` temp data | the [`ListDrag`] a panel keeps across frames |
//! | `ui.input` pointer position and release | [`Pointer`] passed to [`ListDrag::begin_frame`] |
//! | `Sense` (drag, or drag + click) | [`Grip`]; the panel attaches its own mouse-down and click handlers |
//! | `Response::drag_started` | [`ListDrag::begin`] from the grip's mouse-down handler |
//! | Escape consumed in `with_order` | [`ListDrag::cancel`] from the panel's key handler |
//! | `widgets::insertion_line` painter | [`InsertionLine`] and [`insertion_line`] |
//! | `widgets::drag_ghost` painter | [`DragGhost`] and [`drag_ghost`] |
//! | per-row flags in `ui.data` temp data | the panel's map, remapped by [`move_flags`] / [`remove_flags`] |
//! | `list_drag::drop_slot` | [`drop_slot`] (pure) |
//!
//! # What is not here
//!
//! The grip's icon: each panel has its own icon set, so this module gives the handle's box and
//! when it shows ([`GripHandle`], [`Grip::icon_offset`]) and the panel paints the icon. The
//! cursor is the panel's too, through [`Grip::cursor`]. The drag is not GPUI's drag-and-drop:
//! like the layers panel, it is ordinary mouse events and a state machine, which is what the
//! reference is.

use std::collections::BTreeMap;

use figcraft_engine::cmd::lists::{moved_index, removed_index};
use gpui::{
    div, point, px, rgb, size, Bounds, CursorStyle, Div, ParentElement, Pixels, Point,
    SharedString, Styled,
};

use crate::theme;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The width of a row's grip, and the inset of the insertion line: figcraft's `widgets::PAD`.
pub const PAD: f32 = 16.0;

/// The size of the handle icon drawn in the grip.
pub const HANDLE: f32 = 12.0;

/// The gap between the pointer and the drag ghost, in points.
const GHOST_X: f32 = 14.0;
/// The gap above the pointer of the drag ghost, in points.
const GHOST_Y: f32 = 10.0;

// ---------------------------------------------------------------------------
// The drop slot
// ---------------------------------------------------------------------------

/// Which end of a list is on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListOrder {
    /// The model's last item is shown first, at the top (the Design panel's paints).
    Reversed,
    /// The model's first item is shown first (pages, an interaction's actions).
    Model,
}

/// One row as the slot maths sees it: its model index and the area it covers (its header plus
/// anything open under it).
pub type RowExtent = (usize, Bounds<Pixels>);

/// Where item `from` lands when dropped at `p` over `rows` (top to bottom, in the order the list
/// shows them): its new model index and the insertion line's y. `None` outside the list (half a
/// row of slack above and below) or where it would stay put.
///
/// This is figcraft's `list_drag::drop_slot` 1:1, with `reversed: bool` spelled [`ListOrder`].
pub fn drop_slot(
    rows: &[RowExtent],
    from: usize,
    p: Point<Pixels>,
    order: ListOrder,
) -> Option<(usize, Pixels)> {
    let first = rows.first()?.1;
    let last = rows.last()?.1;
    let slack = first.size.height.min(last.size.height) * 0.5;
    let area = Bounds::from_corners(
        point(first.left().min(last.left()), first.top() - slack),
        point(first.right().max(last.right()), last.bottom() + slack),
    );
    if !area.contains(&p) {
        return None;
    }
    let n = rows.len();
    let shown = rows.iter().position(|(i, _)| *i == from)?;
    // The gap under the pointer: how many rows sit above it.
    let gap = rows.iter().filter(|(_, r)| r.center().y < p.y).count();
    if gap == shown || gap == shown + 1 {
        return None;
    }
    let y = match (gap.checked_sub(1).and_then(|g| rows.get(g)), rows.get(gap)) {
        (Some((_, above)), Some((_, below))) => (above.bottom() + below.top()) * 0.5,
        (None, _) => first.top(),
        (_, None) => last.bottom(),
    };
    // Shown position once moved, then its model index.
    let at = if gap > shown { gap - 1 } else { gap };
    Some((
        match order {
            ListOrder::Reversed => n - 1 - at,
            ListOrder::Model => at,
        },
        y,
    ))
}

// ---------------------------------------------------------------------------
// The pointer
// ---------------------------------------------------------------------------

/// What the pointer's primary button is doing this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerState {
    /// Nothing is held and nothing was let go.
    Up,
    /// The primary button is held.
    Down,
    /// The primary button was let go this frame.
    Released,
}

/// The pointer as the panel last saw it: where it is and what the button is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    /// Where it is, if the window has seen it.
    pub position: Option<Point<Pixels>>,
    /// What the primary button is doing.
    pub state: PointerState,
}

// ---------------------------------------------------------------------------
// The grip
// ---------------------------------------------------------------------------

/// Whether a row shows its drag handle, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GripHandle {
    /// The pointer is elsewhere: no handle.
    Hidden,
    /// The pointer is over the row: the handle shows.
    Hovered,
    /// The row is being dragged: the handle shows.
    Dragging,
}

impl GripHandle {
    /// Whether the handle shows at all.
    pub fn shown(self) -> bool {
        !matches!(self, GripHandle::Hidden)
    }
}

/// One row's grip, handed back from [`ListDrag::row`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grip {
    /// The strip that starts the drag, in window coordinates.
    pub bounds: Bounds<Pixels>,
    /// The row the grip belongs to, in window coordinates.
    pub header: Bounds<Pixels>,
    /// Whether the handle shows, and why.
    pub handle: GripHandle,
}

impl Grip {
    /// The 12×12 box the handle icon is drawn in, in window coordinates.
    pub fn icon(&self) -> Bounds<Pixels> {
        Bounds::centered_at(self.bounds.center(), size(px(HANDLE), px(HANDLE)))
    }

    /// The handle icon's offset from the row's top-left corner, for drawing inside the row.
    pub fn icon_offset(&self) -> Point<Pixels> {
        point(
            px(((PAD - HANDLE) * 0.5).max(0.0)),
            ((self.header.size.height - px(HANDLE)) * 0.5).max(px(0.0)),
        )
    }

    /// The cursor the grip asks for: the grab hand while hovered. While dragging the ghost
    /// carries the grabbing hand instead.
    pub fn cursor(&self) -> Option<CursorStyle> {
        match self.handle {
            GripHandle::Hovered => Some(CursorStyle::OpenHand),
            GripHandle::Hidden | GripHandle::Dragging => None,
        }
    }
}

// ---------------------------------------------------------------------------
// The drag
// ---------------------------------------------------------------------------

/// What a frame of dragging shows, and what a release does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DragFrame {
    /// On release over a slot: the move, as model indices.
    pub moved: Option<ListMove>,
    /// While dragging over a slot: the model index it would land at.
    pub target: Option<usize>,
    /// While dragging over a slot: the insertion line.
    pub line: Option<InsertionLine>,
    /// While dragging: the label following the pointer.
    pub ghost: Option<DragGhost>,
}

/// A row moving: `from` and `to` are model indices, for `fill.move` and friends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListMove {
    /// The item's index before the move.
    pub from: usize,
    /// Its index after the move.
    pub to: usize,
}

/// Where a dragged row will land: an accent line across `x0..x1` at `y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InsertionLine {
    /// The left end.
    pub x0: Pixels,
    /// The right end.
    pub x1: Pixels,
    /// The y of the line.
    pub y: Pixels,
}

/// What a drag carries, following the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct DragGhost {
    /// Where the pointer is.
    pub at: Point<Pixels>,
    /// The dragged row's label.
    pub label: SharedString,
}

/// One list's drag, kept by the panel across frames.
///
/// A frame is [`begin_frame`](Self::begin_frame), one [`row`](Self::row) or
/// [`row_by`](Self::row_by) per row, then [`finish`](Self::finish). The panel feeds the drag
/// from its event handlers: [`begin`](Self::begin) on a grip's mouse-down, [`cancel`](Self::cancel)
/// on Escape. It is the reference's `ListDrag`, with egui's per-frame construction replaced by
/// this explicit frame and egui's temp data replaced by the state below.
#[derive(Clone, Debug, PartialEq)]
pub struct ListDrag {
    /// The list's name, for element selectors.
    list: SharedString,
    /// Which end of the list is on top.
    order: ListOrder,
    /// The item being dragged (model index).
    dragging: Option<usize>,
    /// The rows registered this frame, top to bottom: model index and covered area.
    rows: Vec<RowExtent>,
    /// What the pointer carries.
    label: Option<SharedString>,
    /// The pointer this frame.
    pointer: Pointer,
}

impl ListDrag {
    /// A list shown topmost item first (the model's last), as the Design panel shows paints.
    pub fn new(list: &str) -> Self {
        Self::with_order(list, ListOrder::Reversed)
    }

    /// A list shown in model order, first item on top (pages, an interaction's actions).
    pub fn in_order(list: &str) -> Self {
        Self::with_order(list, ListOrder::Model)
    }

    fn with_order(list: &str, order: ListOrder) -> Self {
        Self {
            list: SharedString::from(list),
            order,
            dragging: None,
            rows: Vec::new(),
            label: None,
            pointer: Pointer {
                position: None,
                state: PointerState::Up,
            },
        }
    }

    /// The list's name.
    pub fn list(&self) -> &str {
        &self.list
    }

    /// Which end of the list is on top.
    pub fn order(&self) -> ListOrder {
        self.order
    }

    /// The item being dragged (model index).
    pub fn dragging(&self) -> Option<usize> {
        self.dragging
    }

    /// The element selector of item `index`'s grip, so a test can find the row.
    pub fn grip_selector(&self, index: usize) -> String {
        format!("list-drag-{}-{index}", self.list)
    }

    /// Start a frame: forget the last frame's rows and read the pointer. A drag whose release
    /// this list never saw (it was not shown) is over.
    pub fn begin_frame(&mut self, pointer: Pointer) {
        self.rows.clear();
        self.pointer = pointer;
        if self.dragging.is_some() && pointer.state == PointerState::Up {
            self.cancel();
        }
    }

    /// Item `index` (model order) was laid out with its main row at `header`, covering
    /// `extent` (the header plus anything open under it). Its grip starts a drag carrying
    /// `label`.
    pub fn row(
        &mut self,
        index: usize,
        header: Bounds<Pixels>,
        extent: Bounds<Pixels>,
        label: impl FnOnce() -> String,
    ) -> Grip {
        let handle = match self.dragging {
            Some(dragged) if dragged == index => GripHandle::Dragging,
            Some(_) => GripHandle::Hidden,
            None => match self.pointer.position {
                Some(p) if header.contains(&p) => GripHandle::Hovered,
                _ => GripHandle::Hidden,
            },
        };
        self.register(index, extent, label);
        Grip {
            bounds: Bounds::new(header.origin, size(px(PAD), header.size.height)),
            header,
            handle,
        }
    }

    /// Item `index` laid out over `extent`, dragged by the whole row (the pages list).
    pub fn row_by(&mut self, index: usize, extent: Bounds<Pixels>, label: impl FnOnce() -> String) {
        self.register(index, extent, label);
    }

    fn register(&mut self, index: usize, extent: Bounds<Pixels>, label: impl FnOnce() -> String) {
        if self.dragging == Some(index) {
            self.label = Some(SharedString::from(label()));
        }
        self.rows.push((index, extent));
    }

    /// Item `index`'s drag started: its row's mouse-down. The label is captured from the next
    /// frame's [`row`](Self::row).
    pub fn begin(&mut self, index: usize) {
        self.dragging = Some(index);
        self.label = None;
    }

    /// The drag is over: Escape, or a release this list never saw.
    pub fn cancel(&mut self) {
        self.dragging = None;
        self.label = None;
    }

    /// After the rows: while dragging, the insertion line and the dragged label; on release
    /// over the list, the move. The rows are consumed.
    pub fn finish(&mut self) -> DragFrame {
        let mut frame = DragFrame::default();
        if let Some(from) = self.dragging {
            let position = self.pointer.position;
            let target = position.and_then(|p| drop_slot(&self.rows, from, p, self.order));
            if let Some((to, y)) = target {
                frame.target = Some(to);
                if let Some(span) = self.span() {
                    frame.line = Some(InsertionLine {
                        x0: span.left() + px(PAD),
                        x1: span.right() - px(PAD),
                        y,
                    });
                }
            }
            if let (Some(at), Some(label)) = (position, self.label.as_ref()) {
                frame.ghost = Some(DragGhost {
                    at,
                    label: label.clone(),
                });
            }
            if self.pointer.state == PointerState::Released {
                self.cancel();
                if let Some(to) = frame.target {
                    frame.moved = Some(ListMove { from, to });
                }
            }
        }
        self.rows.clear();
        frame
    }

    /// The area all rows cover.
    fn span(&self) -> Option<Bounds<Pixels>> {
        self.rows.iter().map(|(_, r)| *r).reduce(|a, b| a.union(&b))
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The insertion line as an absolutely positioned element: two points of accent across the
/// list. Put it in the list's relative container, after the rows.
pub fn insertion_line(line: InsertionLine) -> Div {
    div()
        .absolute()
        .left(line.x0)
        .top(line.y - px(1.0))
        .w((line.x1 - line.x0).max(px(0.0)))
        .h(px(2.0))
        .bg(rgb(theme::tokens_now().accent))
}

/// The drag ghost as an absolutely positioned element: the label in a small outlined box at the
/// pointer, with the grabbing hand. Put it in the list's relative container, last.
pub fn drag_ghost(ghost: DragGhost) -> Div {
    div()
        .absolute()
        .left(ghost.at.x + px(GHOST_X))
        .top(ghost.at.y + px(GHOST_Y))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(5.0))
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::tokens_now().accent))
        .text_size(px(11.0))
        .text_color(rgb(theme::tokens_now().text))
        .cursor(CursorStyle::ClosedHand)
        .child(ghost.label)
}

// ---------------------------------------------------------------------------
// Per-row flags
// ---------------------------------------------------------------------------

/// Keep per-row flags with their rows when item `from` of a list moves to `to`.
///
/// The reference stores an `Option<bool>` per row in egui's temp data and rewrites every key
/// through `moved_index`; a GPUI panel keeps the same flags in a map of its own (an open row,
/// an expanded section), so this is that rewrite over the map. A row without a flag stays
/// without one.
pub fn move_flags<T>(flags: &mut BTreeMap<usize, T>, from: usize, to: usize) {
    let old = std::mem::take(flags);
    for (index, flag) in old {
        flags.insert(moved_index(index, from, to), flag);
    }
}

/// Keep per-row flags with their rows when item `removed` of a list goes; its own flag goes
/// with it.
pub fn remove_flags<T>(flags: &mut BTreeMap<usize, T>, removed: usize) {
    let old = std::mem::take(flags);
    for (index, flag) in old {
        if let Some(index) = removed_index(index, removed) {
            flags.insert(index, flag);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(index: usize, top: f32) -> RowExtent {
        (
            index,
            Bounds::new(point(px(0.0), px(top)), size(px(240.0), px(32.0))),
        )
    }

    /// Three rows shown topmost first: model index 2 at the top.
    fn rows(n: usize) -> Vec<RowExtent> {
        (0..n).map(|k| row(n - 1 - k, k as f32 * 32.0)).collect()
    }

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn pointer(x: f32, y: f32, state: PointerState) -> Pointer {
        Pointer {
            position: Some(at(x, y)),
            state,
        }
    }

    #[test]
    fn drop_slots_map_to_model_indices() {
        let r = rows(3);
        // Drag the bottom item (model 0, shown last) above the top one: it becomes the top (2).
        assert_eq!(
            drop_slot(&r, 0, at(100.0, 4.0), ListOrder::Reversed),
            Some((2, px(0.0)))
        );
        // Between the first and second rows: model 1.
        assert_eq!(
            drop_slot(&r, 0, at(100.0, 40.0), ListOrder::Reversed),
            Some((1, px(32.0)))
        );
        // Around itself: no move.
        assert_eq!(drop_slot(&r, 0, at(100.0, 70.0), ListOrder::Reversed), None);
        assert_eq!(drop_slot(&r, 0, at(100.0, 95.0), ListOrder::Reversed), None);
        // The top item to the bottom: model 0.
        assert_eq!(
            drop_slot(&r, 2, at(100.0, 95.0), ListOrder::Reversed),
            Some((0, px(96.0)))
        );
        // Outside the list, or an item it doesn't show.
        assert_eq!(
            drop_slot(&r, 2, at(100.0, 200.0), ListOrder::Reversed),
            None
        );
        assert_eq!(drop_slot(&r, 2, at(400.0, 95.0), ListOrder::Reversed), None);
        assert_eq!(drop_slot(&r, 7, at(100.0, 4.0), ListOrder::Reversed), None);
        assert_eq!(drop_slot(&[], 0, at(0.0, 0.0), ListOrder::Reversed), None);
    }

    #[test]
    fn lists_in_model_order_drop_at_the_shown_slot() {
        // Shown in model order: model index k at row k.
        let r: Vec<RowExtent> = (0..3).map(|k| row(k, k as f32 * 32.0)).collect();
        // The first item below the last: model 2.
        assert_eq!(
            drop_slot(&r, 0, at(100.0, 95.0), ListOrder::Model),
            Some((2, px(96.0)))
        );
        // The last item above the first: model 0.
        assert_eq!(
            drop_slot(&r, 2, at(100.0, 4.0), ListOrder::Model),
            Some((0, px(0.0)))
        );
        // The first between the second and third: model 1.
        assert_eq!(
            drop_slot(&r, 0, at(100.0, 70.0), ListOrder::Model),
            Some((1, px(64.0)))
        );
        assert_eq!(drop_slot(&r, 1, at(100.0, 40.0), ListOrder::Model), None);
    }

    #[test]
    fn the_handle_shows_over_the_hovered_row_and_the_dragged_one() {
        let mut drag = ListDrag::new("fills");
        drag.begin_frame(pointer(10.0, 40.0, PointerState::Up));
        let hovered = drag.row(0, row_bounds(32.0), row_bounds(32.0), || "Fill 1".into());
        assert_eq!(hovered.handle, GripHandle::Hovered);
        assert_eq!(hovered.cursor(), Some(CursorStyle::OpenHand));
        let away = drag.row(1, row_bounds(0.0), row_bounds(0.0), || "Fill 2".into());
        assert_eq!(away.handle, GripHandle::Hidden);
        assert_eq!(away.cursor(), None);

        drag.begin(1);
        drag.begin_frame(pointer(10.0, 40.0, PointerState::Down));
        let dragged = drag.row(1, row_bounds(0.0), row_bounds(0.0), || "Fill 2".into());
        assert_eq!(dragged.handle, GripHandle::Dragging);
        let other = drag.row(0, row_bounds(32.0), row_bounds(32.0), || "Fill 1".into());
        assert_eq!(other.handle, GripHandle::Hidden);
    }

    fn row_bounds(top: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.0), px(top)), size(px(240.0), px(32.0)))
    }

    /// Register the three rows of `rows(3)` on `drag`.
    fn register_three(drag: &mut ListDrag) {
        for k in 0..3 {
            drag.row(
                2 - k,
                row_bounds(k as f32 * 32.0),
                row_bounds(k as f32 * 32.0),
                || format!("Row {}", 2 - k),
            );
        }
    }

    #[test]
    fn a_release_over_a_slot_moves_the_row_once() {
        let mut drag = ListDrag::new("fills");
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Down));
        register_three(&mut drag);
        drag.begin(0);
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Down));
        register_three(&mut drag);

        // Held: the line shows the slot, and nothing has moved yet.
        let held = drag.finish();
        assert_eq!(held.moved, None);
        assert_eq!(held.target, Some(1));
        assert_eq!(drag.dragging(), Some(0));

        // Released over the same slot: one move, and the drag is over.
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Released));
        register_three(&mut drag);
        let released = drag.finish();
        assert_eq!(released.moved, Some(ListMove { from: 0, to: 1 }));
        assert_eq!(drag.dragging(), None);
    }

    #[test]
    fn the_line_spans_the_rows_and_the_ghost_follows_the_pointer() {
        let mut drag = ListDrag::new("fills");
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Down));
        register_three(&mut drag);
        drag.begin(0);
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Down));
        register_three(&mut drag);

        let frame = drag.finish();
        assert_eq!(
            frame.line,
            Some(InsertionLine {
                x0: px(PAD),
                x1: px(240.0 - PAD),
                y: px(32.0),
            })
        );
        let ghost = frame.ghost.expect("the dragged row carries a label");
        assert_eq!(ghost.at, at(100.0, 40.0));
        assert_eq!(ghost.label.as_ref(), "Row 0");
    }

    #[test]
    fn escape_cancels_the_drag() {
        let mut drag = ListDrag::new("fills");
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Down));
        register_three(&mut drag);
        drag.begin(1);
        drag.cancel();
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Released));
        register_three(&mut drag);
        let frame = drag.finish();
        assert_eq!(frame.moved, None);
        assert_eq!(frame.line, None);
        assert_eq!(frame.ghost, None);
    }

    #[test]
    fn a_drag_whose_release_was_missed_is_over() {
        let mut drag = ListDrag::new("fills");
        drag.begin(1);
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Up));
        assert_eq!(drag.dragging(), None);
    }

    #[test]
    fn a_frame_forgets_the_last_frames_rows() {
        let mut drag = ListDrag::new("fills");
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Down));
        register_three(&mut drag);
        drag.begin(0);

        // No rows registered this frame: there is nothing to drop onto.
        drag.begin_frame(pointer(100.0, 40.0, PointerState::Released));
        let frame = drag.finish();
        assert_eq!(frame.moved, None);
        assert_eq!(frame.line, None);
    }

    #[test]
    fn whole_rows_are_dragged_by_row_by() {
        let mut drag = ListDrag::in_order("pages");
        drag.begin_frame(pointer(100.0, 95.0, PointerState::Released));
        for k in 0..3 {
            drag.row_by(k, row_bounds(k as f32 * 32.0), || format!("Page {k}"));
        }
        drag.begin(0);
        // `row_by` captured the label on the frame the drag started on the next frame.
        drag.begin_frame(pointer(100.0, 95.0, PointerState::Released));
        for k in 0..3 {
            drag.row_by(k, row_bounds(k as f32 * 32.0), || format!("Page {k}"));
        }
        let frame = drag.finish();
        assert_eq!(frame.moved, Some(ListMove { from: 0, to: 2 }));
        assert_eq!(frame.ghost.expect("labelled").label.as_ref(), "Page 0");
    }

    #[test]
    fn flags_follow_their_rows_when_one_moves() {
        let mut flags = BTreeMap::from([(0, "open"), (2, "draft")]);
        move_flags(&mut flags, 0, 2);
        assert_eq!(flags, BTreeMap::from([(1, "draft"), (2, "open")]));

        // A move the other way puts them back.
        move_flags(&mut flags, 2, 0);
        assert_eq!(flags, BTreeMap::from([(0, "open"), (2, "draft")]));
    }

    #[test]
    fn flags_follow_their_rows_when_one_is_removed() {
        let mut flags = BTreeMap::from([(0, "a"), (1, "b"), (2, "c")]);
        remove_flags(&mut flags, 1);
        assert_eq!(flags, BTreeMap::from([(0, "a"), (1, "c")]));
    }
}
