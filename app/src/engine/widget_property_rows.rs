//! Property rows: a fill, stroke or effect row of the Design panel as a thing to copy, as the
//! help center's "Copy and paste properties between layers" describes: click a row to highlight
//! it, Cmd/Ctrl+C copies that one paint or effect, select another layer, Cmd/Ctrl+V pastes it.
//!
//! Ported from figcraft's `ui-egui/src/property_rows.rs`. This is the model: which list a row is
//! in and the command it copies or pastes, the highlighted row and the copied property with the
//! clipboard facts that decide whether a paste takes it, and where the highlight moves when the
//! list is reordered or a row removed. The egui drawing and the key routing (`FigApp`'s UI
//! state) have no Spool counterpart yet; the Inspector and the shell would own them.
//!
//! A copy keeps its kind: a stroke never lands in the fills, whatever row is highlighted.

use figcraft_doc::NodeId;
use figcraft_engine::Clipboard;
use gpui::Bounds;
use gpui::Pixels;

/// Which list of the Design panel a row belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyKind {
    Fill,
    Stroke,
    Effect,
}

impl PropertyKind {
    /// The command that copies row `index` of this list.
    pub fn copy_command(self) -> &'static str {
        match self {
            Self::Fill => "fill.copy",
            Self::Stroke => "stroke.copy",
            Self::Effect => "effect.copy",
        }
    }

    /// The command that pastes the copied paint or effect.
    pub fn paste_command(self) -> &'static str {
        match self {
            Self::Fill => "fill.paste",
            Self::Stroke => "stroke.paste",
            Self::Effect => "effect.paste",
        }
    }

    /// What the system clipboard gets when the copy has no text of its own: the marker that
    /// also stands for copied layers, so a paste never makes a text layer of it.
    pub fn marker(self) -> &'static str {
        match self {
            Self::Fill => "figcraft://clipboard/fill",
            Self::Stroke => "figcraft://clipboard/stroke",
            Self::Effect => "figcraft://clipboard/effect",
        }
    }

    /// Whether the engine clipboard still holds a copy of this kind.
    pub fn on_clipboard(self, clipboard: &Clipboard) -> bool {
        match self {
            Self::Fill => clipboard.paint.as_ref().is_some_and(|(fills, _)| *fills),
            Self::Stroke => clipboard.paint.as_ref().is_some_and(|(fills, _)| !*fills),
            Self::Effect => clipboard.effect.is_some(),
        }
    }
}

/// The row highlighted in the Design panel. It belongs to the layers selected when it was
/// clicked, and goes when they are no longer the selection.
#[derive(Clone, Debug, PartialEq)]
pub struct Highlight {
    pub kind: PropertyKind,
    /// The paint's or effect's index in its list (model order: the top one is the last).
    pub index: usize,
    /// The selection the row was highlighted on.
    pub ids: Vec<NodeId>,
    /// The file it was highlighted in.
    pub doc: u64,
    /// Where the row was drawn this frame (`None` until it draws): a press elsewhere lets it
    /// go, and so does a frame it isn't drawn in.
    pub rect: Option<Bounds<Pixels>>,
}

impl Highlight {
    /// Whether row `index` of the `kind` list is the highlighted one: the background it is
    /// drawn with.
    pub fn is_row(&self, kind: PropertyKind, index: usize) -> bool {
        self.kind == kind && self.index == index
    }
}

/// A paint or effect copied from its row: Cmd/Ctrl+V pastes it rather than the copied layers
/// while it is the last thing copied.
#[derive(Clone, Debug, PartialEq)]
pub struct Copied {
    pub kind: PropertyKind,
    /// The engine clipboard's layers generation at the copy: a layer copy since moves it on.
    pub layers_generation: u64,
    /// What the copy put on the system clipboard (`None`: a programmatic copy, which never
    /// writes it). A user's paste takes the property only while the system clipboard is still
    /// that.
    pub mirror: Option<String>,
}

/// Where a removed row was among the paint or effect lists, as the engine's own index moves.
///
/// The highlighted row follows its paint or effect when its list is reordered (`from` moved to
/// `to`) or one is removed (`to` is `None`); it goes with a removed one.
pub fn follow(index: usize, from: usize, to: Option<usize>) -> Option<usize> {
    match to {
        Some(to) => Some(figcraft_engine::cmd::lists::moved_index(index, from, to)),
        None => figcraft_engine::cmd::lists::removed_index(index, from),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_has_its_commands_and_its_marker() {
        for (kind, copy, paste, marker) in [
            (
                PropertyKind::Fill,
                "fill.copy",
                "fill.paste",
                "figcraft://clipboard/fill",
            ),
            (
                PropertyKind::Stroke,
                "stroke.copy",
                "stroke.paste",
                "figcraft://clipboard/stroke",
            ),
            (
                PropertyKind::Effect,
                "effect.copy",
                "effect.paste",
                "figcraft://clipboard/effect",
            ),
        ] {
            assert_eq!(kind.copy_command(), copy);
            assert_eq!(kind.paste_command(), paste);
            assert_eq!(kind.marker(), marker);
        }
    }

    #[test]
    fn the_clipboard_kind_is_what_was_copied() {
        let mut clipboard = Clipboard::default();
        assert!(!PropertyKind::Fill.on_clipboard(&clipboard));
        assert!(!PropertyKind::Stroke.on_clipboard(&clipboard));
        assert!(!PropertyKind::Effect.on_clipboard(&clipboard));
        let paint = figcraft_doc::color::Paint::solid(figcraft_doc::color::Color::BLACK);
        clipboard.paint = Some((true, paint.clone()));
        assert!(
            PropertyKind::Fill.on_clipboard(&clipboard),
            "a fill was copied"
        );
        assert!(
            !PropertyKind::Stroke.on_clipboard(&clipboard),
            "not a stroke"
        );
        clipboard.paint = Some((false, paint));
        assert!(!PropertyKind::Fill.on_clipboard(&clipboard));
        assert!(PropertyKind::Stroke.on_clipboard(&clipboard));
        clipboard.effect = Some(figcraft_doc::Effect {
            kind: figcraft_doc::EffectKind::LayerBlur(Default::default()),
            visible: true,
        });
        assert!(PropertyKind::Effect.on_clipboard(&clipboard));
    }

    #[test]
    fn a_highlight_names_one_row() {
        let highlight = Highlight {
            kind: PropertyKind::Stroke,
            index: 2,
            ids: vec![NodeId(4)],
            doc: 7,
            rect: None,
        };
        assert!(highlight.is_row(PropertyKind::Stroke, 2));
        assert!(!highlight.is_row(PropertyKind::Stroke, 1));
        assert!(
            !highlight.is_row(PropertyKind::Fill, 2),
            "a fill row is another list"
        );
    }

    #[test]
    fn the_highlight_follows_its_row_and_goes_with_it() {
        // Row 2 moved to 0: the highlight is at 0.
        assert_eq!(follow(2, 2, Some(0)), Some(0));
        // Row 0 moved to 2: the highlighted row 2 shifts down one.
        assert_eq!(follow(2, 0, Some(2)), Some(1));
        // A row after the highlight moved: it stays.
        assert_eq!(follow(1, 3, Some(4)), Some(1));
        // The highlighted row removed: gone.
        assert_eq!(follow(2, 2, None), None);
        // One below it removed: it moves down.
        assert_eq!(follow(2, 0, None), Some(1));
    }
}
