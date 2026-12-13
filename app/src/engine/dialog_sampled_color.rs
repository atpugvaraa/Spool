//! A colour picked with the eyedropper while holding Cmd/Ctrl+Shift becomes a colour style or a
//! colour variable, as in the reference app: the eyedropper asks for this window
//! (`dialog.createFromColor`), which asks which to make, what to call it and (a variable) in which
//! collection, then runs `style.create` or `variable.create`.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/sampled_color.rs`. The model is the reference's;
//! the window is a GPUI element and every command leaves through the host's engine.

use figcraft_doc::color::Color;
use figcraft_doc::Document;
use serde_json::{json, Value};

use super::panel_variables::unique_name;

/// The window's state: the colour, what to make of it and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct SampledColor {
    /// The document it was picked in: the window goes when another is in front.
    pub uid: u64,
    /// `#RRGGBB`.
    pub color: String,
    /// A variable (else a style).
    pub variable: bool,
    pub name: String,
    /// The local collection a variable goes in (`None`: a new one).
    pub collection: Option<String>,
}

impl SampledColor {
    /// `dialog.createFromColor {color}` from the eyedropper: the window for `doc`, with the next
    /// free style name ("Color 1"…) and its first collection.
    pub fn request(data: &Value, uid: u64, doc: &Document) -> Option<Self> {
        let color = data
            .get("color")
            .and_then(Value::as_str)
            .and_then(Color::from_hex_or_name)?;
        let collection = figcraft_engine::library::local_collections(doc)
            .next()
            .map(|c| c.id.clone());
        Some(Self {
            uid,
            color: color.to_css_hex(),
            variable: false,
            name: next_name(doc, "Color"),
            collection,
        })
    }

    /// The command that makes what this asks for: a paint style, a colour variable in its
    /// collection, or (no collection) a new collection and the variable in it, one undo step.
    pub fn create_params(&self, doc: &Document) -> (&'static str, Value) {
        let name = self.name.trim();
        if !self.variable {
            return (
                "style.create",
                json!({"type": "paint", "name": name, "value": self.color}),
            );
        }
        let variable = |collection: Value| json!({"collection": collection, "name": name, "type": "color", "value": self.color});
        match &self.collection {
            Some(collection) => ("variable.create", variable(json!(collection))),
            None => {
                let taken = |name: &str| {
                    doc.variables
                        .collections
                        .iter()
                        .any(|collection| collection.name == name)
                };
                let collection = unique_name("Collection", taken);
                let new = json!({
                    "command": "variable.createCollection",
                    "params": {"name": collection, "modes": ["Mode 1"]},
                    "as": "collection"
                });
                let add = json!({
                    "command": "variable.create",
                    "params": variable(json!({"$ref": "collection"}))
                });
                (
                    "command.batch",
                    json!({"label": "Create variable", "commands": [new, add]}),
                )
            }
        }
    }
}

/// `base N` with the smallest N no style of the document is named.
pub fn next_name(doc: &Document, base: &str) -> String {
    (1..)
        .map(|number| format!("{base} {number}"))
        .find(|name| doc.styles.iter().all(|style| &style.name != name))
        .unwrap_or_else(|| base.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Document {
        Document::new("sampled")
    }

    #[test]
    fn a_request_reads_the_colour_and_the_next_name() {
        let sampled = SampledColor::request(&json!({"color": "#ff0000"}), 7, &doc())
            .expect("a readable colour");
        assert_eq!(sampled.uid, 7);
        assert_eq!(sampled.color, "#FF0000");
        assert_eq!(sampled.name, "Color 1");
        assert!(!sampled.variable);
        assert_eq!(sampled.collection, None, "a document with no collection");
    }

    #[test]
    fn a_request_without_a_readable_colour_asks_nothing() {
        assert!(SampledColor::request(&json!({}), 1, &doc()).is_none());
        assert!(SampledColor::request(&json!({"color": "not a colour"}), 1, &doc()).is_none());
    }

    #[test]
    fn a_style_create_carries_the_paint() {
        let mut sampled =
            SampledColor::request(&json!({"color": "#00ff00"}), 1, &doc()).expect("a colour");
        sampled.name = "  Brand green  ".to_owned();
        let (command, params) = sampled.create_params(&doc());
        assert_eq!(command, "style.create");
        assert_eq!(params["type"], "paint");
        assert_eq!(params["name"], "Brand green", "the name is trimmed");
        assert_eq!(params["value"], "#00FF00");
    }

    #[test]
    fn a_variable_goes_in_its_collection() {
        let mut sampled =
            SampledColor::request(&json!({"color": "#0000ff"}), 1, &doc()).expect("a colour");
        sampled.variable = true;
        sampled.collection = Some("collection-1".to_owned());
        let (command, params) = sampled.create_params(&doc());
        assert_eq!(command, "variable.create");
        assert_eq!(params["collection"], "collection-1");
        assert_eq!(params["type"], "color");
        assert_eq!(params["value"], "#0000FF");
    }

    #[test]
    fn a_variable_without_a_collection_creates_one_in_the_same_undo_step() {
        let mut sampled =
            SampledColor::request(&json!({"color": "#123456"}), 1, &doc()).expect("a colour");
        sampled.variable = true;
        let (command, params) = sampled.create_params(&doc());
        assert_eq!(command, "command.batch");
        assert_eq!(
            params["commands"][0]["command"],
            "variable.createCollection"
        );
        assert_eq!(params["commands"][0]["params"]["name"], "Collection");
        assert_eq!(params["commands"][1]["command"], "variable.create");
        assert_eq!(
            params["commands"][1]["params"]["collection"],
            json!({"$ref": "collection"})
        );
    }

    #[test]
    fn the_next_name_counts_from_one() {
        assert_eq!(next_name(&doc(), "Color"), "Color 1");
        assert_eq!(next_name(&doc(), "Paint"), "Paint 1");
    }
}
