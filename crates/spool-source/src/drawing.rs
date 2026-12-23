//! An `<svg>` layer: curves, tilted shapes, lettering and pictures cut to shape.
//!
//! The layer is a frame, sized and placed by CSS like any other. What is drawn in it comes from
//! the markup every time the project is read, by the engine's own SVG import, so the markup stays
//! the only copy. Those shapes have no record in `lamine.yaml` and are locked: the project has no
//! way yet to write a change to one of them.

use std::collections::BTreeMap;

use base64::Engine as _;
use figcraft_doc::{Document, NodeId};

use crate::reader::{attribute, find_tag_end, parse_attributes, source_key_for, ReadError};

/// Where the frame of a drawing keeps its markup, for a project it is copied into.
const MARKUP: &str = "spool.svg";

/// What a drawing's `<svg>` tag says about the layer, not about what is in it.
const OF_THE_LAYER: &[&str] = &[
    "data-spool-id",
    "id",
    "class",
    "style",
    "width",
    "height",
    "x",
    "y",
];

/// An `<svg>` element as the project has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Drawing {
    /// The element, its own tag without what CSS and `lamine.yaml` say.
    pub markup: String,
    /// The size its attributes give, for what CSS leaves out.
    pub size: [Option<String>; 2],
}

/// The element `source[from..to]`, whose open tag ends before `content`.
pub(crate) fn drawing(
    file: &str,
    source: &str,
    from: usize,
    content: usize,
    to: usize,
) -> Result<Drawing, ReadError> {
    let tag = source.get(from + "<svg".len()..content).unwrap_or("");
    let tag = tag.trim_end_matches(['>', '/']);
    let attributes = parse_attributes(file, tag, from)?;
    let mut markup = "<svg".to_owned();
    for (name, value) in &attributes {
        if OF_THE_LAYER.contains(&name.as_str()) || name.starts_with("xmlns") {
            continue;
        }
        // SVG tells these two from their small letters.
        let name = match name.as_str() {
            "viewbox" => "viewBox",
            "preserveaspectratio" => "preserveAspectRatio",
            name => name,
        };
        let quote = if value.contains('"') { '\'' } else { '"' };
        markup.push_str(&format!(" {name}={quote}{value}{quote}"));
    }
    markup.push('>');
    let inside = source.get(content..to).unwrap_or("");
    markup.push_str(inside);
    markup.push_str("</svg>");
    let length = |name: &str| {
        let value = attribute(&attributes, name)?.first()?.trim().to_owned();
        let number = value.trim_end_matches("px");
        number.parse::<f64>().ok().map(|n| format!("{n}px"))
    };
    Ok(Drawing {
        markup,
        size: [length("width"), length("height")],
    })
}

/// The markup of the drawing `node` is the frame of.
pub fn markup_of(document: &Document, node: NodeId) -> Option<&str> {
    let node = document.node(node)?;
    node.plugin_data.get(MARKUP).map(String::as_str)
}

/// The drawing `node` is part of.
pub fn drawing_around(document: &Document, node: NodeId) -> Option<NodeId> {
    let mut up = document.node(node)?.parent;
    while let Some(id) = up {
        if markup_of(document, id).is_some() {
            return Some(id);
        }
        up = document.node(id)?.parent;
    }
    None
}

/// Draw `markup` in the frame `host`. Returns what could not be drawn.
pub(crate) fn draw(
    document: &mut Document,
    host: NodeId,
    file: &str,
    markup: &str,
    sources: &BTreeMap<String, String>,
) -> Vec<String> {
    let Some(frame) = document.node_mut(host) else {
        return Vec::new();
    };
    frame.clip = true;
    frame
        .plugin_data
        .insert(MARKUP.to_owned(), markup.to_owned());
    let (width, height) = (frame.width, frame.height);
    if width <= 0.0 || height <= 0.0 {
        return vec!["it needs a width and a height".to_owned()];
    }
    let mut missing = Vec::new();
    let filled = with_pictures(file, markup, sources, &mut missing);
    let opened = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{width}\" height=\"{height}\"{}",
        filled.strip_prefix("<svg").unwrap_or("></svg>")
    );
    // Somewhere else first: its layers get ids that are the same every time.
    let mut aside = Document::new("Drawing");
    let Some(page) = aside.current_page.or(aside.pages.first().copied()) else {
        return missing;
    };
    if markup.contains("<text") {
        // Text is left out while no font is known, and an app may still be looking for them.
        figcraft_text::scan_system_fonts();
    }
    let drawn = figcraft_svg::import_svg_with_notes(
        &mut aside,
        opened.as_bytes(),
        page,
        0.0,
        0.0,
        "Drawing",
    );
    let drawn = match drawn {
        Ok(drawn) => drawn,
        Err(error) => {
            missing.push(format!("it is not a drawing: {error}"));
            return missing;
        }
    };
    let layers: Vec<NodeId> = aside.subtree(drawn.frame).into_iter().skip(1).collect();
    let keys: Vec<String> = (0..layers.len())
        .map(|at| format!("drawing {}/{at}", host.0))
        .collect();
    let ids = crate::manifest::ids_for(keys.iter().map(String::as_str));
    let mut placed: BTreeMap<NodeId, NodeId> = [(drawn.frame, host)].into();
    for (layer, key) in layers.iter().zip(&keys) {
        let Some(node) = aside.node(*layer) else {
            continue;
        };
        let parent = node.parent.and_then(|parent| placed.get(&parent)).copied();
        let (Some(parent), Some(id)) = (parent, ids.get(key)) else {
            continue;
        };
        let mut id = NodeId(*id);
        while document.node(id).is_some() {
            id = NodeId(id.0 + 1);
        }
        let mut node = node.clone();
        node.id = id;
        node.children.clear();
        node.locked = parent == host;
        if document.insert(node, parent, None).is_ok() {
            placed.insert(*layer, id);
        }
    }
    document.images.append(&mut aside.images);
    missing.extend(drawn.notes);
    missing
}

/// Every place `markup` names a file, as the range of the name.
fn names(markup: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = markup.get(from..).and_then(|rest| rest.find("href=")) {
        let start = from + at + "href=".len() + 1;
        from = start;
        let quote = markup.get(start - 1..start).unwrap_or("");
        if quote != "\"" && quote != "'" {
            continue;
        }
        let Some(length) = markup.get(start..).and_then(|rest| rest.find(quote)) else {
            break;
        };
        let name = markup.get(start..start + length).unwrap_or("");
        if !name.is_empty() && !name.starts_with(['#', '/']) && !name.contains(':') {
            found.push(start..start + length);
        }
        from = start + length;
    }
    found
}

fn with_pictures(
    file: &str,
    markup: &str,
    sources: &BTreeMap<String, String>,
    missing: &mut Vec<String>,
) -> String {
    let mut filled = markup.to_owned();
    for range in names(markup).into_iter().rev() {
        let name = markup.get(range.clone()).unwrap_or("");
        let picture = source_key_for(file, name).and_then(|key| sources.get(&key));
        match picture.filter(|picture| picture.starts_with("data:")) {
            Some(picture) => filled.replace_range(range, picture),
            None => missing.push(format!("the picture {name} was not found")),
        }
    }
    filled
}

/// The pictures the pages in `sources` have in their drawings, by their path in the project.
/// Whoever reads the project adds each to `sources` as [`picture`] gives it.
pub fn pictures(sources: &BTreeMap<String, String>) -> Vec<String> {
    let mut found = Vec::new();
    let pages = sources
        .iter()
        .filter(|(file, _)| file.ends_with(".html") || file.ends_with(".htm"));
    for (file, source) in pages {
        let mut from = 0;
        while let Some(at) = source.get(from..).and_then(|rest| rest.find("<image")) {
            let start = from + at + "<image".len();
            let Ok(Some(end)) = find_tag_end(file, source, start) else {
                break;
            };
            let tag = source.get(start..end).unwrap_or("");
            let keys = names(tag)
                .into_iter()
                .filter_map(|range| source_key_for(file, tag.get(range)?));
            found.extend(keys);
            from = end;
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// A picture's bytes in the form a drawing takes them in. `None` for a file that is not one.
pub fn picture(bytes: &[u8]) -> Option<String> {
    let kind = match bytes {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, 0xff, ..] => "jpeg",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:image/{kind};base64,{bytes}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use crate::reader::{adopt, read_with_diagnostics, Read};
    use figcraft_doc::{Node, NodeKind};

    /// One red pixel.
    const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

    const PAGE: &str = r##"<main data-spool-id="page" style="width: 400px; height: 300px">
      <svg data-spool-id="art" class="a" style="position: absolute; left: 20px; top: 10px; width: 200px; height: 100px" viewBox="0 0 100 50">
        <style>.a { fill: #ff0000 }</style>
        <clipPath id="cut"><path d="M0 0 L40 0 L20 40 Z"/></clipPath>
        <image href="../assets/dot.png" width="40" height="40" clip-path="url(#cut)"/>
        <rect id="tilted" x="40" y="10" width="20" height="10" fill="#0044ff" transform="rotate(30 50 15)"/>
        <text x="10" y="40" font-size="8">Blue 青に</text>
      </svg>
      <p data-spool-id="after">After</p>
    </main>"##;

    fn read(page: &str, pictures: bool) -> Read {
        let mut sources: BTreeMap<String, String> =
            [("pages/index.html".to_owned(), page.to_owned())].into();
        if pictures {
            let bytes = base64::engine::general_purpose::STANDARD.decode(DOT);
            for key in super::pictures(&sources) {
                assert_eq!(key, "assets/dot.png");
                let bytes = bytes.as_ref().expect("a picture");
                sources.insert(key, picture(bytes).expect("a picture"));
            }
        }
        let manifest = adopt(&Manifest::default(), &sources).expect("layers");
        let keys: Vec<&str> = manifest.nodes.iter().map(|n| n.key.as_str()).collect();
        assert_eq!(keys, ["page", "art", "after"], "a shape is not a record");
        read_with_diagnostics(&manifest, &sources).expect("reads")
    }

    fn named<'a>(document: &'a Document, name: &str) -> &'a Node {
        let found = document.nodes().find(|node| node.name == name);
        found.unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn a_drawing_is_a_layer_with_its_shapes_in_it() {
        let read = read(PAGE, true);
        let document = &read.document;
        let art = named(document, "Art");
        assert_eq!((art.width, art.height), (200.0, 100.0));
        let at = figcraft_geom::translation(art.transform);
        assert_eq!((at.x, at.y), (20.0, 10.0));
        assert!(art.fills.is_empty() && art.clip);
        let tilted = named(document, "tilted");
        assert!((tilted.width - 40.0).abs() < 0.01, "twice its viewBox size");
        let [a, b, ..] = tilted.transform.as_coeffs();
        assert!((b.atan2(a).to_degrees() - 30.0).abs() < 0.01);
        let shapes: Vec<&Node> = document
            .nodes()
            .filter(|node| drawing_around(document, node.id) == Some(art.id))
            .collect();
        assert!(shapes.iter().any(|node| node.is_mask), "the picture is cut");
        assert!(shapes.iter().any(
            |node| matches!(&node.kind, NodeKind::Text(text) if text.characters == "Blue 青に")
        ));
        assert_eq!(document.images.len(), 1);
        assert!(art
            .children
            .iter()
            .all(|id| document.node(*id).is_some_and(|node| node.locked)));
        let after = named(document, "After");
        assert_eq!(drawing_around(document, after.id), None);
    }

    #[test]
    fn a_drawing_has_the_same_layers_every_time_and_says_which_picture_is_missing() {
        let (with, without) = (read(PAGE, true), read(PAGE, false));
        assert_eq!(with.document, read(PAGE, true).document);
        let said: Vec<String> = without.unresolved.iter().map(|u| u.to_string()).collect();
        assert!(
            said.iter().any(|line| line.contains("../assets/dot.png")),
            "{said:?}"
        );
    }

    #[test]
    fn the_size_can_be_the_tags_own() {
        let page = r#"<main data-spool-id="page"><svg data-spool-id="art" width="64" height="32px" viewBox="0 0 2 1"><circle cx="1" cy=".5" r=".5"/></svg><p data-spool-id="after">After</p></main>"#;
        let read = read(page, false);
        let art = named(&read.document, "Art");
        assert_eq!((art.width, art.height), (64.0, 32.0));
        assert_eq!(art.children.len(), 1);
    }
}
