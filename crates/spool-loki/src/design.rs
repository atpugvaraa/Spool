//! Save points as designs: what they look like, and what changed between two of them in the words
//! and pictures of a designer.

use std::collections::BTreeMap;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::devcompare::{compare_docs, ChangeKind, LayerChange};
use figcraft_geom::Rect;
use spool_source::manifest::Manifest;
use tiny_skia::{Color, Paint, Pixmap, PixmapPaint, Rect as Area, Transform};

use super::{Error, Files, Loki, PointId, Result};

impl Loki {
    /// A save point as the design it holds.
    pub fn design(&self, id: &PointId) -> Result<Document> {
        self.compile(&self.point(id)?.files)
    }

    fn compile(&self, files: &Files) -> Result<Document> {
        let mut sources = BTreeMap::new();
        for (name, stored) in files {
            // What a design is read from. Anything else is an asset, and can be large.
            let text = [".html", ".htm", ".css", ".svg", ".yaml"];
            if text.iter().any(|end| name.to_lowercase().ends_with(end)) {
                if let Ok(text) = String::from_utf8(self.get(stored)?) {
                    sources.insert(name.clone(), text);
                }
            }
        }
        for name in spool_source::drawing::pictures(&sources) {
            if let Some(stored) = files.get(&name) {
                if let Some(picture) = spool_source::drawing::picture(&self.get(stored)?) {
                    sources.insert(name, picture);
                }
            }
        }
        let unreadable = |why: String| Error::Unreadable(why);
        let manifest = sources
            .get("lamine.yaml")
            .ok_or_else(|| unreadable("it has no lamine.yaml".to_owned()))?;
        let manifest = Manifest::from_yaml(manifest).map_err(|e| unreadable(e.to_string()))?;
        let design = spool_source::reader::read(&manifest, &sources);
        let design = design.map_err(|e| unreadable(e.to_string()))?;
        // Settled as an opened document is, or that would show up as changes against one.
        let opened = figcraft_engine::DocState::new(design, None);
        let mut design = std::sync::Arc::unwrap_or_clone(opened.doc);
        figcraft_engine::settle(&mut design);
        Ok(design)
    }

    /// A name for a save point nobody named.
    pub(super) fn name_for(&self, before: &Files, after: &Files) -> String {
        match (self.compile(before), self.compile(after)) {
            (Ok(before), Ok(after)) => changes_in_words(&before, &after),
            // A file someone is half way through editing.
            _ => "Changed the source".to_owned(),
        }
    }
}

/// What changed from `before` to `after`, short enough to be a name: "Added Button, moved Hero".
pub fn changes_in_words(before: &Document, after: &Document) -> String {
    let comparison = compare_docs(before, after);
    let mut said: Vec<(&str, Vec<&LayerChange>)> = Vec::new();
    for change in &comparison.changes {
        let verb = verb(change);
        match said.iter_mut().find(|(known, _)| *known == verb) {
            Some((_, changes)) => changes.push(change),
            None => said.push((verb, vec![change])),
        }
    }
    let parts: Vec<String> = said
        .iter()
        .map(|(verb, changes)| match changes.as_slice() {
            [one] if *verb == "changed" => {
                let mut what: Vec<&str> =
                    one.properties.iter().map(|p| p.property.as_str()).collect();
                what.dedup();
                match what.as_slice() {
                    [a] => format!("changed {a} of {}", one.name),
                    [a, b] => format!("changed {a} and {b} of {}", one.name),
                    _ => format!("changed {}", one.name),
                }
            }
            [one] => format!("{verb} {}", one.name),
            [one, two] => format!("{verb} {} and {}", one.name, two.name),
            [one, rest @ ..] => format!("{verb} {} and {} more", one.name, rest.len()),
            [] => String::new(),
        })
        .collect();
    let mut text = parts.join(", ");
    if text.is_empty() {
        return "Nothing you can see changed".to_owned();
    }
    if let Some((end, _)) = text.char_indices().nth(90) {
        text.truncate(end);
        text.push('…');
    }
    let mut letters = text.chars();
    let first = letters.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(letters).collect()
}

fn verb(change: &LayerChange) -> &'static str {
    let only = |names: &[&str]| {
        let mut properties = change.properties.iter();
        properties.all(|p| names.contains(&p.property.as_str()))
    };
    match change.change {
        ChangeKind::Added => "added",
        ChangeKind::Removed => "removed",
        ChangeKind::Changed if only(&["x", "y"]) => "moved",
        ChangeKind::Changed if only(&["width", "height", "x", "y"]) => "resized",
        ChangeKind::Changed if only(&["name"]) => "renamed",
        ChangeKind::Changed => "changed",
    }
}

const SIDE: f64 = 1400.0;
const GAP: u32 = 32;

/// `before` and `after` next to each other as a PNG, drawn at the same place and scale: the
/// top-level layers something changed in, removed layers outlined in red on the left, added ones
/// in green and changed ones in amber on the right. The whole page when `before` is `None`.
///
/// `None` when there is nothing to draw.
pub fn picture(before: Option<&Document>, after: &Document) -> Option<Vec<u8>> {
    let changes = before.map(|before| compare_docs(before, after).changes);
    let sides: Vec<&Document> = before.into_iter().chain([after]).collect();
    let mut shown: Vec<NodeId> = Vec::new();
    for doc in &sides {
        for page in &doc.pages {
            for id in doc.node(*page)?.children.iter().copied() {
                let touched = changes.as_ref().is_none_or(|changes| {
                    changes
                        .iter()
                        .any(|c| c.id == id || doc.subtree(id).contains(&c.id))
                });
                if touched && !shown.contains(&id) {
                    shown.push(id);
                }
            }
        }
    }
    let boxes = sides.iter().flat_map(|doc| {
        let ids = shown.iter();
        ids.filter_map(|id| figcraft_render::export_bounds(doc, *id))
    });
    let area = boxes.reduce(|a, b| Rect {
        x0: a.x0.min(b.x0),
        y0: a.y0.min(b.y0),
        x1: a.x1.max(b.x1),
        y1: a.y1.max(b.y1),
    })?;
    let scale = (SIDE / (area.x1 - area.x0).max(area.y1 - area.y0).max(1.0)).min(2.0);
    let panes: Vec<Pixmap> = sides
        .iter()
        .map(|doc| {
            // In the page's own order, so what covers what is right.
            let on_page = doc.pages.iter().filter_map(|page| doc.node(*page));
            let ids = on_page.flat_map(|page| page.children.iter().copied());
            let ids: Vec<NodeId> = ids.filter(|id| shown.contains(id)).collect();
            figcraft_render::render_area(doc, &ids, area, scale)
        })
        .collect::<Option<_>>()?;
    let (w, h) = (panes.first()?.width(), panes.first()?.height());
    let count = u32::try_from(panes.len()).ok()?;
    let mut out = Pixmap::new(w * count + GAP * (count + 1), h + GAP * 2)?;
    out.fill(Color::from_rgba8(0xe6, 0xe6, 0xe6, 0xff));
    for (n, (doc, pane)) in sides.iter().zip(&panes).enumerate() {
        let left = GAP + u32::try_from(n).ok()? * (w + GAP);
        let at = Transform::from_translate(left as f32, GAP as f32);
        let paper = Area::from_xywh(0.0, 0.0, w as f32, h as f32)?;
        out.fill_rect(paper, &color(0xff, 0xff, 0xff), at, None);
        out.draw_pixmap(0, 0, pane.as_ref(), &PixmapPaint::default(), at, None);
        let old = before.is_some() && n == 0;
        for change in changes.iter().flatten() {
            let kind = change.change;
            let is_page = doc.node(change.id).is_none_or(figcraft_doc::Node::is_page);
            if is_page || (kind == ChangeKind::Removed) != old {
                continue;
            }
            let Some(b) = doc.world_bounds(change.id) else {
                continue;
            };
            let paint = match kind {
                ChangeKind::Added => color(0x1f, 0x9d, 0x55),
                ChangeKind::Removed => color(0xd9, 0x2d, 0x20),
                ChangeKind::Changed => color(0xe0, 0x8a, 0x00),
            };
            let to = |x: f64, y: f64| {
                (
                    ((x - area.x0) * scale) as f32,
                    ((y - area.y0) * scale) as f32,
                )
            };
            outline(&mut out, to(b.x0, b.y0), to(b.x1, b.y1), &paint, at);
        }
    }
    out.encode_png().ok()
}

fn color(r: u8, g: u8, b: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, 0xff);
    paint
}

/// A 3 px frame just outside the box from `a` to `b`.
fn outline(out: &mut Pixmap, a: (f32, f32), b: (f32, f32), paint: &Paint, at: Transform) {
    const W: f32 = 3.0;
    let (x0, y0, x1, y1) = (a.0 - W, a.1 - W, b.0 + W, b.1 + W);
    let sides = [
        (x0, y0, x1, y0 + W),
        (x0, y1 - W, x1, y1),
        (x0, y0, x0 + W, y1),
        (x1 - W, y0, x1, y1),
    ];
    for (l, t, r, b) in sides {
        if let Some(side) = Area::from_ltrb(l, t, r, b) {
            out.fill_rect(side, paint, at, None);
        }
    }
}
