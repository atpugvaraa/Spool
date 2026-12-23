//! Turning a design that is only a tab into a `.spool` project.
//!
//! A project is what Spool saves: files anyone can read, with branches an agent can work on. Not
//! everything the editor can draw has a place in one yet, so what was written is read back and
//! compared, and a design that would lose something stays as it is.

use std::path::{Path, PathBuf};

use figcraft_doc::geom::Affine;
use figcraft_doc::{Document, FileKind, Node};
use gpui::Context;
use spool_loki::About;

use super::AppShell;
use crate::engine::source_edits::save_engine_document;

/// How many layers a refusal names.
const NAMED: usize = 3;

/// Whether there is nothing in the design: no layer, or one frame with nothing in it.
pub(super) fn is_blank(doc: &Document) -> bool {
    let mut layers = doc.nodes().filter(|node| !is_page(node));
    match (layers.next(), layers.next()) {
        (None, _) => true,
        (Some(only), None) => only.kind.is_frame_like() && only.children.is_empty(),
        _ => false,
    }
}

fn is_page(node: &Node) -> bool {
    matches!(node.kind, figcraft_doc::NodeKind::Page { .. })
}

/// The first name of `name.spool`, `name 2.spool`… in `folder` that nothing has.
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let name = name.replace(['/', '\\', ':'], "-");
    let paths = std::iter::once(format!("{name}.spool"))
        .chain((2..).map(|number| format!("{name} {number}.spool")));
    let mut paths = paths.map(|file| folder.join(file));
    paths
        .find(|path| !path.exists())
        .unwrap_or_else(|| folder.join("Untitled.spool"))
}

/// The layers of `design` that `project`, read back from its files, does not have as they were.
fn lost(design: &Document, project: &Document) -> Vec<String> {
    let alike = |doc: &Document, node: &Node| {
        let mut node = node.clone();
        // Ignoring auto layout says nothing where there is none.
        let parent = node.parent.and_then(|parent| doc.node(parent));
        if parent.is_none_or(|parent| parent.layout.is_none()) {
            node.child_layout.absolute = false;
        }
        // A text is drawn in its style's colour, or in its fill when that has none.
        if let Some(own) = node.kind.text().and_then(|text| text.style.fills.clone()) {
            node.fills = own;
        } else if let figcraft_doc::NodeKind::Text(text) = &mut node.kind {
            text.style.fills = Some(node.fills.clone());
        }
        // The page is another one: a project makes its own.
        node.parent = node.parent.filter(|p| !doc.node(*p).is_none_or(is_page));
        // Laying out what is already laid out can move it by less than anyone can see.
        let seen = |length: f64| (length * 1e6).round() / 1e6;
        node.transform = Affine::new(node.transform.as_coeffs().map(seen));
        (node.width, node.height) = (seen(node.width), seen(node.height));
        node
    };
    let layers = design.nodes().filter(|node| !is_page(node));
    let mut lost: Vec<String> = layers
        .filter(|node| {
            let back = project.node(node.id);
            back.is_none_or(|back| !alike(design, node).same_design(&alike(project, back)))
        })
        .map(|node| format!("“{}”", node.name))
        .collect();
    if lost.len() > NAMED {
        let more = lost.len() - NAMED;
        lost.truncate(NAMED);
        lost.push(format!("{more} more"));
    }
    if design.pages.len() > 1 {
        lost.push("the pages after the first".to_owned());
    }
    if design.styles != project.styles {
        lost.push("its styles".to_owned());
    }
    if design.variables != project.variables {
        lost.push("its variables".to_owned());
    }
    if design.comments != project.comments {
        lost.push("its comments".to_owned());
    }
    lost
}

/// Whether `path` names a project rather than a file of the engine's.
pub(super) fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ending == "spool")
}

/// Whether two documents hold the same design.
pub(super) fn same(one: &Document, other: &Document) -> bool {
    lost(one, other).is_empty() && lost(other, one).is_empty()
}

/// Write `design` as a project at `path`, which must not be there yet. On a refusal nothing is
/// left behind.
pub(super) fn write(design: &Document, path: &Path) -> Result<(), String> {
    if design.kind != FileKind::Design {
        return Err("a board cannot be a .spool project yet".to_owned());
    }
    let made = crate::spool_project::create(path);
    made.map_err(|error| format!("it could not be made: {error}"))?;
    if is_blank(design) {
        return Ok(());
    }
    let mut design = design.clone();
    figcraft_engine::settle(&mut design);
    let kept = save_engine_document(path, &design)
        .map_err(|error| error.to_string())
        .and_then(|_| crate::project_open::open_project(path).map_err(|error| error.to_string()))
        .and_then(|project| match lost(&design, &project.engine.document) {
            lost if lost.is_empty() => Ok(()),
            lost => Err(format!(
                "a .spool project cannot hold this yet: {}",
                lost.join(", ")
            )),
        });
    if kept.is_err() {
        // Made just above, by this.
        let _ = std::fs::remove_dir_all(path);
    }
    kept
}

impl AppShell {
    /// Make the design in tab `uid` the project at `path`, and open that in its place.
    pub(super) fn make_project(
        &mut self,
        uid: u64,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let design = {
            let session = self.session.borrow();
            let tab = session.docs.iter().find(|tab| tab.uid == uid);
            tab.map(|tab| std::sync::Arc::clone(tab.document_itself()))
        };
        let design = design.ok_or("the design was closed")?;
        // One project is open at a time: the one before is saved and closed.
        if self.project_document.is_some_and(|project| project != uid) {
            self.keep(&About::automatic())
                .map_err(|error| format!("the open project could not be saved first: {error:?}"))?;
        }
        write(&design, path)?;
        let others = {
            let mut session = self.session.borrow_mut();
            let gone = [Some(uid), self.project_document];
            let mut docs = std::mem::take(&mut session.docs);
            docs.retain(|tab| {
                let of = tab.branch_of.as_ref().map(|(main, _)| *main);
                !gone.contains(&Some(tab.uid)) && (of.is_none() || !gone.contains(&of))
            });
            session.active = 0;
            docs
        };
        self.open_path(&path.to_string_lossy(), cx);
        self.session.borrow_mut().docs.extend(others);
        cx.notify();
        Ok(())
    }

    /// Make sure the design in front is in a project, for an agent to have files to work on.
    pub(super) fn ready_project(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let front = {
            let session = self.session.borrow();
            let tab = session.ds().ok();
            tab.map(|tab| {
                let main = tab.branch_of.as_ref().map_or(tab.uid, |(main, _)| *main);
                (main, tab.doc.name.clone(), tab.path.clone())
            })
        };
        let Some((uid, name, path)) = front else {
            return Err("Open or make a design first.".to_owned());
        };
        if self.grove.is_some() && self.project_document == Some(uid) {
            return Ok(());
        }
        let beside = path.as_deref().and_then(|path| Path::new(path).parent());
        let folder = beside.map_or_else(super::close::usual_folder, Path::to_path_buf);
        let path = free_path(&folder, &name);
        self.make_project(uid, &path, cx).map_err(|why| {
            format!("An agent works on the files of a .spool project, and {why}. Your design is as it was.")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_engine::Session;
    use serde_json::json;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("spool-to-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        folder
    }

    fn drawn(steps: &[(&str, serde_json::Value)]) -> Document {
        let mut session = Session::new();
        session.execute("file.new", &json!({})).expect("a design");
        for (command, params) in steps {
            session.execute(command, params).expect(command);
        }
        session.doc().expect("the design").clone()
    }

    #[test]
    fn a_design_becomes_a_project_with_everything_in_it() {
        let folder = scratch("plain");
        let design = drawn(&[
            (
                "node.create",
                json!({ "type": "frame", "name": "Card", "x": 40, "y": 20, "width": 300, "height": 200 }),
            ),
            (
                "node.create",
                json!({ "type": "rectangle", "name": "Box", "x": 400, "y": 20, "width": 80, "height": 60 }),
            ),
            (
                "node.set",
                json!({ "props": { "fill": "#3366cc", "cornerRadius": 12, "opacity": 0.5 } }),
            ),
            (
                "node.create",
                json!({ "type": "text", "name": "Hello", "x": 40, "y": 300, "text": "Hello & welcome" }),
            ),
        ]);
        let path = free_path(&folder, "My design");
        write(&design, &path).expect("it can be one");
        let back = crate::project_open::open_project(&path).expect("opens");
        assert_eq!(lost(&design, &back.engine.document), Vec::<String>::new());
        assert_eq!(
            free_path(&folder, "My design"),
            folder.join("My design 2.spool")
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Every layer is new to the project, as after merging an agent's page into a changed design.
    #[test]
    fn a_page_of_nested_layouts_is_the_same_after_it_was_saved() {
        let folder = scratch("nested");
        let from = folder.join("From.spool");
        std::fs::create_dir_all(&from).expect("a folder");
        let page = r#"<style>
            .page { display: flex; flex-direction: column; align-items: center; width: 900px; background-color: #faf7f0; }
            .bar { display: flex; justify-content: space-between; align-items: center; width: 900px; padding: 16px 32px; }
            .menu { display: flex; gap: 24px; }
            .cards { display: flex; flex-wrap: wrap; column-gap: 24px; row-gap: 8px; padding: 40px; }
            .card { display: flex; flex-direction: column; gap: 12px; width: 240px; min-height: 90px; padding: 20px; border: 1px solid #ddd6ea; border-radius: 16px; }
            .title { width: 200px; font-size: 30px; color: #243126; text-align: center; }
            .dot { position: absolute; left: 8px; top: 9px; width: 10px; height: 10px; border-radius: 5px; background-color: #3f5c45; }
            </style>
            <main class="page" data-spool-id="page">
              <div class="bar" data-spool-id="bar"><p data-spool-id="brand">Bloom &amp; co</p>
                <div class="menu" data-spool-id="menu"><p data-spool-id="one">One</p><p data-spool-id="two">Two</p></div></div>
              <div class="cards" data-spool-id="cards">
                <div class="card" data-spool-id="card-a"><p class="title" data-spool-id="title-a">A long title that wraps</p><div class="dot" data-spool-id="dot"></div></div>
                <div class="card" data-spool-id="card-b"><p class="title" data-spool-id="title-b">B</p></div></div>
            </main>"#;
        let sources = [("index.html".to_owned(), page.to_owned())].into();
        let listed = spool_source::reader::adopt(&Default::default(), &sources).expect("layers");
        std::fs::write(from.join("index.html"), page).expect("written");
        std::fs::write(from.join("lamine.yaml"), listed.to_yaml().expect("a list"))
            .expect("written");
        let design = crate::project_open::open_project(&from)
            .expect("opens")
            .engine
            .document;

        let to = folder.join("To.spool");
        write(&design, &to).expect("nothing is lost");
        let back = crate::project_open::open_project(&to)
            .expect("opens")
            .engine
            .document;
        assert!(same(&design, &back));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_design_that_would_lose_something_is_refused_and_leaves_nothing() {
        let folder = scratch("rich");
        let design = drawn(&[(
            "node.create",
            json!({ "type": "star", "name": "Sparkle", "x": 0, "y": 0, "width": 80, "height": 80 }),
        )]);
        let path = folder.join("Rich.spool");
        let why = write(&design, &path).expect_err("a star has no place in one");
        assert!(why.contains("Sparkle"), "{why}");
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_layer_moved_by_a_rounding_is_the_same_layer() {
        let frame =
            json!({ "type": "frame", "name": "Page", "x": 0, "y": 0, "width": 300, "height": 200 });
        let design = drawn(&[("node.create", frame)]);
        let moved = |by: f64| {
            let mut moved = design.clone();
            let page = moved.find_by_name("Page", None);
            let page = moved
                .node_mut(*page.first().expect("a page"))
                .expect("there");
            page.transform = Affine::translate((by, 0.0));
            moved
        };
        assert!(same(&design, &moved(1e-14)));
        assert!(!same(&design, &moved(0.01)));
    }

    #[test]
    fn an_empty_design_is_blank_and_one_with_a_layer_is_not() {
        assert!(is_blank(&drawn(&[])));
        let frame =
            json!({ "type": "frame", "name": "Page", "x": 0, "y": 0, "width": 300, "height": 200 });
        assert!(is_blank(&drawn(&[("node.create", frame)])));
        let shape = json!({ "type": "rectangle", "name": "Box", "x": 0, "y": 0, "width": 30, "height": 20 });
        assert!(!is_blank(&drawn(&[("node.create", shape)])));
    }
}
