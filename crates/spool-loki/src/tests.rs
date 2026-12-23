#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use proptest::prelude::*;

use super::store::stopping::LEFT;
use super::*;

/// A project folder that goes away with the test.
struct Project(PathBuf);

type Held = BTreeMap<String, Vec<u8>>;

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("spool-loki-{}-{n}.spool", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = Self(root);
        project.write("lamine.yaml", "version: 1\n");
        for (name, text) in files {
            project.write(name, text);
        }
        project
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn remove(&self, name: &str) {
        std::fs::remove_file(self.0.join(name)).unwrap();
    }

    fn loki(&self) -> Loki {
        Loki::open(&self.0).unwrap()
    }

    /// The project's own files, read without any of Loki's code.
    fn files(&self) -> Held {
        fn walk(folder: &Path, inside: &str, out: &mut Held) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let name = entry.file_name().into_string().unwrap();
                if name == ".loki" {
                    continue;
                }
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, &format!("{inside}{name}/"), out);
                } else {
                    out.insert(format!("{inside}{name}"), std::fs::read(path).unwrap());
                }
            }
        }
        let mut out = Held::new();
        walk(&self.0, "", &mut out);
        out
    }

    fn current(&self) -> String {
        self.loki().status().unwrap().unwrap().current
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn save(project: &Project, name: &str) -> Option<PointId> {
    project.loki().save(&About::named(name)).unwrap()
}

/// Two branches that differ in every way files can: changed, added, removed, a file where the
/// other has a folder, and a folder of its own.
fn two_branches() -> (Project, Held, Held) {
    let project = Project::new(&[
        ("pages/index.html", "<main>calm</main>"),
        ("styles/site.css", "a { color: grey }"),
        ("art", "a file called art"),
        ("old/only/here.svg", "<svg/>"),
    ]);
    save(&project, "Calm");
    let calm = project.files();
    project.loki().branch("loud", None).unwrap();
    project.loki().switch("loud").unwrap();
    project.write("pages/index.html", "<main>LOUD</main>");
    project.remove("old/only/here.svg");
    project.remove("art");
    project.write("art/logo.png", [0, 159, 146, 150, 255]);
    project.write("new/deep/er.css", "");
    save(&project, "Loud");
    let loud = project.files();
    project.loki().switch(TRUNK).unwrap();
    (project, calm, loud)
}

#[test]
fn switching_gives_back_every_file_exactly() {
    let (project, calm, loud) = two_branches();
    assert_eq!(project.files(), calm);
    project.loki().switch("loud").unwrap();
    assert_eq!(project.files(), loud);
    assert!(!project.0.join("old").exists(), "emptied folders go too");
    project.loki().switch(TRUNK).unwrap();
    assert_eq!(project.files(), calm);
}

#[test]
fn switching_keeps_changes_nobody_saved() {
    let (project, ..) = two_branches();
    project.write("pages/index.html", "<main>unsaved</main>");
    project.write("sketch.svg", "<svg>new</svg>");
    let edited = project.files();
    let saved = project.loki().switch("loud").unwrap();
    assert!(saved.is_some(), "it says it made a save point");
    project.loki().switch(TRUNK).unwrap();
    assert_eq!(project.files(), edited);
}

#[test]
fn a_save_with_nothing_new_makes_nothing() {
    let project = Project::new(&[("a.css", "a")]);
    assert_eq!(project.loki().status().unwrap(), None, "not started");
    assert!(
        !project.0.join(".loki").exists(),
        "and asking did not start it"
    );
    assert!(save(&project, "First").is_some());
    assert_eq!(save(&project, "Again"), None);
    project.write("a.css", "b");
    project.write("c.css", "c");
    let changes = project.loki().status().unwrap().unwrap().changes;
    assert_eq!(
        (changes.added, changes.changed),
        (vec!["c.css".into()], vec!["a.css".into()])
    );
    assert!(save(&project, "Second").is_some());
    let names: Vec<String> = project
        .loki()
        .log(None)
        .unwrap()
        .into_iter()
        .map(|(_, p)| p.name)
        .collect();
    assert_eq!(names, ["Second", "First"]);
}

#[test]
fn a_pruned_branch_keeps_everything_and_regrows() {
    let (project, _, loud) = two_branches();
    assert!(matches!(project.loki().prune(TRUNK), Err(Error::OnIt(_))));
    project.loki().prune("loud").unwrap();
    assert!(matches!(
        project.loki().switch("loud"),
        Err(Error::Pruned(_))
    ));
    assert_eq!(project.loki().log(Some("loud")).unwrap().len(), 2);
    project.loki().regrow("loud").unwrap();
    project.loki().switch("loud").unwrap();
    assert_eq!(project.files(), loud);
}

#[test]
fn a_branch_can_start_from_an_older_save_point() {
    let project = Project::new(&[("a.css", "one")]);
    let first = save(&project, "One").unwrap();
    let one = project.files();
    project.write("a.css", "two");
    save(&project, "Two");
    let found = project.loki().find(first.short()).unwrap();
    project.loki().branch("back", Some(&found)).unwrap();
    project.loki().switch("back").unwrap();
    assert_eq!(project.files(), one);
}

#[test]
fn branch_names_are_checked() {
    let project = Project::new(&[]);
    let branch = |name: &str| project.loki().branch(name, None);
    assert!(matches!(branch("  "), Err(Error::BadName)));
    assert!(matches!(branch("two\nlines"), Err(Error::BadName)));
    branch("Hero").unwrap();
    assert!(matches!(branch("hero"), Err(Error::Exists(_))));
    assert!(matches!(
        project.loki().switch("nope"),
        Err(Error::NoBranch(_))
    ));
}

/// Stop at every single change a switch makes to the disk, then open the project again.
#[test]
fn stopping_anywhere_in_a_switch_loses_nothing() {
    let mut stops = 0;
    for at in 0.. {
        let (project, _, loud) = two_branches();
        project.write("pages/index.html", "<main>unsaved</main>");
        project.write("sketch.svg", "<svg>new</svg>");
        let edited = project.files();
        let loki = project.loki();
        LEFT.set(at);
        let done = loki.switch("loud");
        LEFT.set(usize::MAX);
        if done.is_ok() {
            break;
        }
        stops += 1;
        let expected = match project.current().as_str() {
            "loud" => &loud,
            _ => &edited,
        };
        assert_eq!(&project.files(), expected, "stopped at change {at}");
        let status = project.loki().status().unwrap().unwrap();
        assert_eq!(status.branches.len(), 2, "nothing to rescue at {at}");
        project.loki().switch("loud").unwrap();
        assert_eq!(project.files(), loud, "stopped at change {at}");
        project.loki().switch(TRUNK).unwrap();
        assert_eq!(project.files(), edited, "stopped at change {at}");
    }
    assert!(
        stops > 15,
        "the switch was really stopped part way: {stops}"
    );
}

/// The same for the first save point, and for a later one.
#[test]
fn stopping_anywhere_in_a_save_loses_nothing() {
    for started in [false, true] {
        for at in 0.. {
            let project = Project::new(&[("pages/index.html", "one"), ("a.css", "a")]);
            if started {
                save(&project, "One");
                project.write("pages/index.html", "two");
            }
            let before = project.files();
            let loki = project.loki();
            LEFT.set(at);
            let done = loki.save(&About::named("Now"));
            LEFT.set(usize::MAX);
            assert_eq!(project.files(), before, "a save never touches the design");
            if done.is_ok() {
                break;
            }
            save(&project, "Again");
            project.loki().branch("other", None).unwrap();
            project.write("a.css", "changed");
            project.loki().switch("other").unwrap();
            assert_eq!(project.files(), before, "stopped at change {at}");
        }
    }
}

/// Files edited between the stop and the next opening are in no save point.
#[test]
fn edits_made_after_an_interrupted_switch_are_rescued() {
    let mut rescued = 0;
    for at in 0.. {
        let (project, _, loud) = two_branches();
        let loki = project.loki();
        LEFT.set(at);
        let done = loki.switch("loud");
        LEFT.set(usize::MAX);
        if done.is_ok() {
            break;
        }
        project.write("pages/index.html", "<main>edited since</main>");
        let edited = project.files();
        let status = project.loki().status().unwrap().unwrap();
        if status.branches.contains_key("rescued") {
            rescued += 1;
            assert_eq!(project.files(), loud, "the switch was finished");
            assert_eq!(status.branches.len(), 3);
            project.loki().switch("rescued").unwrap();
        }
        assert_eq!(project.files(), edited, "stopped at change {at}");
    }
    assert!(rescued > 5, "{rescued}");
}

#[test]
fn a_damaged_object_is_found_before_any_file_is_touched() {
    let (project, calm, _) = two_branches();
    let loki = project.loki();
    let tip = loki.status().unwrap().unwrap().branches["loud"].tip.clone();
    let stored = loki.point(&tip).unwrap().files["art/logo.png"].clone();
    let text = serde_json::to_value(&stored).unwrap();
    let hash = text["hash"].as_str().unwrap();
    let object = format!(".loki/objects/{}/{}", &hash[..2], &hash[2..]);
    project.write(&object, "not what it was");
    assert!(loki.switch("loud").is_err());
    assert_eq!(project.files(), calm);
    assert_eq!(project.current(), TRUNK);
}

/// Put a save point naming `file` into the project as the tip of a branch, as someone sending a
/// project could.
fn plant(project: &Project, file: &str) {
    let loki = project.loki();
    let mut held = loki.hold(&About::named("Start")).unwrap();
    let mut point = loki.point(&held.tree.branches[TRUNK].tip).unwrap();
    let stored = point.files["a.css"].clone();
    point.files.insert(file.to_owned(), stored);
    let tip = loki.write_point(&point).unwrap();
    held.tree.add("planted", tip);
    loki.write_tree(&held.tree).unwrap();
}

#[test]
fn a_save_point_cannot_write_outside_the_project() {
    for file in [
        "../out.css",
        "/tmp/out.css",
        "a/../../out.css",
        ".loki/tree.json",
        ".LOKI/x",
        ".git/hooks/post-commit",
        "a.css/b",
        "",
    ] {
        let project = Project::new(&[("a.css", "a")]);
        plant(&project, file);
        let before = project.files();
        assert!(
            matches!(project.loki().switch("planted"), Err(Error::Damaged { .. })),
            "{file}"
        );
        assert_eq!(project.files(), before, "{file}");
    }
}

#[cfg(unix)]
#[test]
fn nothing_is_written_or_removed_through_a_link() {
    use std::os::unix::fs::symlink;
    let elsewhere = Project::new(&[("keep.txt", "mine"), ("writing", "mine")]);
    // A folder of the design.
    let project = Project::new(&[("a.css", "a")]);
    plant(&project, "linked/b.css");
    symlink(&elsewhere.0, project.0.join("linked")).unwrap();
    assert!(matches!(
        project.loki().switch("planted"),
        Err(Error::InTheWay(_))
    ));
    // The same in a project that arrives in the middle of a switch.
    let loki = project.loki();
    let mut held = loki.hold(&About::default()).unwrap();
    held.tree.switching = Some("planted".to_owned());
    loki.write_tree(&held.tree).unwrap();
    drop(held);
    assert!(matches!(loki.status(), Err(Error::InTheWay(_))));
    // Loki's own folders.
    let project = Project::new(&[("a.css", "a")]);
    save(&project, "One");
    std::fs::remove_dir_all(project.0.join(".loki/tmp")).unwrap();
    symlink(&elsewhere.0, project.0.join(".loki/tmp")).unwrap();
    assert!(matches!(project.loki().status(), Err(Error::InTheWay(_))));
    let left: Vec<String> = elsewhere.files().into_keys().collect();
    assert_eq!(left, ["keep.txt", "lamine.yaml", "writing"]);
}

#[cfg(unix)]
#[test]
fn a_link_stays_where_it_is_on_every_branch() {
    let (project, ..) = two_branches();
    std::os::unix::fs::symlink("/usr", project.0.join("fonts")).unwrap();
    assert_eq!(
        project.loki().status().unwrap().unwrap().not_stored,
        ["fonts"]
    );
    project.loki().switch("loud").unwrap();
    assert!(project.0.join("fonts").is_symlink());
}

#[test]
fn a_newer_format_is_left_alone() {
    let project = Project::new(&[]);
    save(&project, "One");
    project.write(".loki/tree.json", r#"{"version": 2, "roots": []}"#);
    assert!(matches!(
        project.loki().save(&About::named("Two")),
        Err(Error::Newer(2))
    ));
}

#[derive(Clone, Debug)]
enum Act {
    Write(usize, u8),
    Remove(usize),
    Save,
    Branch(usize),
    Switch(usize),
    Prune(usize),
    Regrow(usize),
}

const NAMES: [&str; 5] = [
    "a.css",
    "pages/b.html",
    "pages/deep/c.html",
    "d",
    "pages/e.svg",
];
const BRANCHES: [&str; 4] = [TRUNK, "one", "two", "three"];

fn acts() -> impl Strategy<Value = Vec<Act>> {
    let act = prop_oneof![
        4 => (0..NAMES.len(), 0..4u8).prop_map(|(n, b)| Act::Write(n, b)),
        2 => (0..NAMES.len()).prop_map(Act::Remove),
        1 => Just(Act::Save),
        2 => (0..BRANCHES.len()).prop_map(Act::Branch),
        3 => (0..BRANCHES.len()).prop_map(Act::Switch),
        1 => (0..BRANCHES.len()).prop_map(Act::Prune),
        1 => (0..BRANCHES.len()).prop_map(Act::Regrow),
    ];
    prop::collection::vec(act, 1..14)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// Whatever is done in whatever order, each branch gives back what it last held.
    #[test]
    fn every_branch_gives_back_what_it_last_held(acts in acts()) {
        let project = Project::new(&[("a.css", "a")]);
        let mut branches: BTreeMap<&str, (Held, bool)> = BTreeMap::new();
        branches.insert(TRUNK, (project.files(), false));
        let mut current = TRUNK;
        for act in acts {
            match act {
                Act::Write(n, byte) => project.write(NAMES[n], [byte]),
                Act::Remove(n) => {
                    let _ = std::fs::remove_file(project.0.join(NAMES[n]));
                }
                Act::Save => { save(&project, "Saved"); }
                Act::Branch(b) => {
                    let made = project.loki().branch(BRANCHES[b], None).is_ok();
                    prop_assert_eq!(made, !branches.contains_key(BRANCHES[b]));
                    branches.entry(BRANCHES[b]).or_insert_with(|| (project.files(), false));
                }
                Act::Switch(b) => {
                    let to = BRANCHES[b];
                    let can = branches.get(to).is_some_and(|(_, pruned)| !pruned);
                    if let Some(branch) = branches.get_mut(current) {
                        branch.0 = project.files();
                    }
                    prop_assert_eq!(project.loki().switch(to).is_ok(), can);
                    if can {
                        current = to;
                    }
                }
                Act::Prune(b) => {
                    let can = branches.contains_key(BRANCHES[b]) && BRANCHES[b] != current;
                    let _ = project.loki().prune(BRANCHES[b]);
                    if can {
                        branches.get_mut(BRANCHES[b]).unwrap().1 = true;
                    }
                }
                Act::Regrow(b) => {
                    let _ = project.loki().regrow(BRANCHES[b]);
                    if let Some(branch) = branches.get_mut(BRANCHES[b]) {
                        branch.1 = false;
                    }
                }
            }
            if let Some(branch) = branches.get_mut(current) {
                branch.0 = project.files();
            }
        }
        for (name, (files, _)) in &branches {
            let _ = project.loki().regrow(name);
            // Trunk alone may never have been started.
            if branches.len() > 1 {
                project.loki().switch(name).unwrap();
            }
            prop_assert_eq!(&project.files(), files, "{}", name);
        }
    }
}

/// The project the app makes and tests with, as a scratch copy.
fn landing() -> Project {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/fixtures/landing.spool");
    let project = Project::new(&[]);
    let mut folders = vec![(fixture, String::new())];
    while let Some((folder, inside)) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let name = format!("{inside}{}", entry.file_name().to_str().unwrap());
            if entry.path().is_dir() {
                folders.push((entry.path(), format!("{name}/")));
            } else {
                project.write(&name, std::fs::read(entry.path()).unwrap());
            }
        }
    }
    project
}

const NOW: std::time::Duration = std::time::Duration::ZERO;

#[test]
fn an_agent_works_in_a_folder_of_its_own() {
    let project = landing();
    let before = project.files();
    let loki = project.loki();
    let work = loki
        .start(None, "Make the hero, bolder.", Some("claude"))
        .unwrap();
    assert_eq!(work.branch, "Make the hero, bolder");
    let page = work.folder.join("pages/index.html");
    let html = std::fs::read_to_string(&page).unwrap();
    assert!(loki.collect(NOW).unwrap().is_empty(), "nothing done yet");
    std::fs::write(&page, html.replace("</h1>", " today</h1>")).unwrap();
    let hour = std::time::Duration::from_secs(3600);
    assert!(
        loki.collect(hour).unwrap().is_empty(),
        "it may still be writing"
    );
    // The folder works wherever a project does.
    let inside = Loki::open(&work.folder).unwrap();
    assert_eq!(inside.collect(NOW).unwrap()[0].branch, work.branch);
    assert_eq!(
        project.files(),
        before,
        "the project someone has open is untouched"
    );
    let log = loki.log(Some(&work.branch)).unwrap();
    assert_eq!(
        (log[0].1.by.as_deref(), log[0].1.auto),
        (Some("claude"), true)
    );
    assert!(
        log[0].1.name.contains("Headline"),
        "named after what changed: {}",
        log[0].1.name
    );
    loki.switch(&work.branch).unwrap();
    assert!(project.files()["pages/index.html"]
        .windows(5)
        .any(|w| w == b"today"));
}

#[test]
fn a_branch_grafts_as_it_is_where_nothing_else_happened() {
    let project = landing();
    let loki = project.loki();
    let work = loki.start(None, "Rewrite it", Some("claude")).unwrap();
    std::fs::write(work.folder.join("notes.html"), "<p  class=odd>as typed").unwrap();
    std::fs::remove_file(work.folder.join("styles/styles.css")).unwrap_or_default();
    loki.collect(NOW).unwrap();
    let theirs = loki.log(Some(&work.branch)).unwrap()[0].1.files.clone();

    // Something changed here since: left for a real merge.
    let page = project.0.join("pages/index.html");
    let html = std::fs::read_to_string(&page).unwrap();
    std::fs::write(&page, html.replace("</h1>", " now</h1>")).unwrap();
    assert_eq!(loki.graft(&work.branch, &About::automatic()).unwrap(), None);
    std::fs::write(&page, html).unwrap();

    let made = loki.graft(&work.branch, &About::named("Merged")).unwrap();
    assert!(made.is_some());
    let status = loki.status().unwrap().unwrap();
    assert_eq!(loki.log(None).unwrap()[0].1.files, theirs);
    assert_eq!(
        loki.save(&About::automatic()).unwrap(),
        None,
        "the folder has it"
    );
    assert_eq!(project.files()["notes.html"], b"<p  class=odd>as typed");
    let base = loki.base(&status.branches[&work.branch].tip, &made.unwrap());
    assert_eq!(
        base.unwrap(),
        Some(status.branches[&work.branch].tip.clone())
    );
}

#[test]
fn an_agent_does_not_have_to_list_the_layers_it_adds() {
    let project = landing();
    let loki = project.loki();
    let work = loki.start(None, "Say more", Some("claude")).unwrap();
    let page = work.folder.join("pages/index.html");
    let html = std::fs::read_to_string(&page).unwrap();
    let more = "</h1><p data-spool-id=\"small-print\">Terms &amp; conditions</p>";
    std::fs::write(&page, html.replace("</h1>", more)).unwrap();
    let made = loki.collect(NOW).unwrap();
    let design = loki.design(&made[0].point).unwrap();
    let added = design.find_by_name("Small print", None);
    let text = design.node(added[0]).and_then(|node| node.kind.text());
    assert_eq!(text.unwrap().characters, "Terms & conditions");
    assert!(loki.collect(NOW).unwrap().is_empty(), "and that is all");
}

#[test]
fn a_work_folder_follows_its_branch_and_keeps_its_own_changes() {
    let project = Project::new(&[("a.css", "a"), ("b.css", "b")]);
    let loki = project.loki();
    let work = loki.start(Some("idea"), "", None).unwrap();
    let commit = |text: &str| {
        let write = |folder: &Path| std::fs::write(folder.join("a.css"), text).map_err(at(folder));
        loki.commit("idea", &About::named("From the app"), write)
            .unwrap()
            .unwrap()
    };
    commit("app");
    loki.collect(NOW).unwrap();
    assert_eq!(
        std::fs::read_to_string(work.folder.join("a.css")).unwrap(),
        "app"
    );
    // Now both.
    commit("app again");
    std::fs::write(work.folder.join("b.css"), "agent").unwrap();
    let made = loki.collect(NOW).unwrap();
    assert_eq!(made[0].branch, "idea 2");
    assert!(loki.collect(NOW).unwrap().is_empty(), "once");
    loki.switch("idea").unwrap();
    assert_eq!(project.files()["a.css"], b"app again");
    loki.switch("idea 2").unwrap();
    assert_eq!(
        (&project.files()["a.css"][..], &project.files()["b.css"][..]),
        (&b"app"[..], &b"agent"[..])
    );
    assert_eq!(
        std::fs::read_to_string(work.folder.join("b.css")).unwrap(),
        "agent"
    );
}

#[test]
fn stopping_anywhere_while_collecting_loses_nothing_and_branches_once() {
    for at_change in 0.. {
        let project = Project::new(&[("a.css", "a"), ("b.css", "b")]);
        let loki = project.loki();
        let work = loki.start(Some("idea"), "", None).unwrap();
        let write = |folder: &Path| std::fs::write(folder.join("a.css"), "app").map_err(at(folder));
        loki.commit("idea", &About::named("App"), write).unwrap();
        std::fs::write(work.folder.join("b.css"), "agent").unwrap();
        LEFT.set(at_change);
        let done = loki.collect(NOW);
        LEFT.set(usize::MAX);
        loki.collect(NOW).unwrap();
        let status = loki.status().unwrap().unwrap();
        let names: Vec<&String> = status.branches.keys().collect();
        assert_eq!(
            names,
            ["idea", "idea 2", "trunk"],
            "stopped at change {at_change}"
        );
        let tip = |name: &str| loki.point(&status.branches[name].tip).unwrap().files;
        assert_ne!(tip("idea")["a.css"], tip("trunk")["a.css"]);
        assert_ne!(tip("idea 2")["b.css"], tip("trunk")["b.css"]);
        if done.is_ok() {
            break;
        }
    }
}

#[test]
fn numbers_are_never_shared_and_old_trees_get_them() {
    let project = Project::new(&[("a.css", "a")]);
    let loki = project.loki();
    for name in ["b", "a", "c"] {
        loki.branch(name, None).unwrap();
    }
    let path = project.0.join(".loki/tree.json");
    let mut tree: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(tree["branches"]["c"]["number"], 3);
    for (_, branch) in tree["branches"].as_object_mut().unwrap() {
        branch.as_object_mut().unwrap().remove("number");
    }
    std::fs::write(&path, tree.to_string()).unwrap();
    let branches = loki.status().unwrap().unwrap().branches;
    let numbers: std::collections::BTreeSet<u32> = branches.values().map(|b| b.number).collect();
    assert_eq!(numbers.len(), 4);
}

#[test]
fn the_base_of_two_branches_is_where_they_parted() {
    let project = Project::new(&[("a.css", "a")]);
    let loki = project.loki();
    save(&project, "One");
    project.write("a.css", "b");
    let parted = save(&project, "Two").unwrap();
    loki.branch("other", None).unwrap();
    project.write("a.css", "c");
    let trunk = save(&project, "Three").unwrap();
    loki.switch("other").unwrap();
    project.write("a.css", "d");
    let other = save(&project, "Four").unwrap();
    assert_eq!(loki.base(&trunk, &other).unwrap(), Some(parted));
    // A graft: from then on they share the other branch's newest save point.
    loki.switch(TRUNK).unwrap();
    let about = About {
        grafts: Some(other.clone()),
        ..About::named("Graft")
    };
    let graft = loki.save(&about).unwrap().unwrap();
    assert_eq!(loki.base(&graft, &other).unwrap(), Some(other));
}

#[test]
fn a_difference_is_a_picture_and_a_few_words() {
    let project = landing();
    let one = save(&project, "").unwrap();
    assert_eq!(project.loki().log(None).unwrap()[0].1.name, "Start");
    let page = String::from_utf8(project.files()["pages/index.html"].clone()).unwrap();
    project.write("pages/index.html", page.replace("</h1>", " today</h1>"));
    let two = save(&project, "").unwrap();
    let loki = project.loki();
    let (a, b) = (loki.design(&one).unwrap(), loki.design(&two).unwrap());
    assert_eq!(changes_in_words(&a, &a), "Nothing you can see changed");
    assert_eq!(loki.log(None).unwrap()[0].1.name, changes_in_words(&a, &b));
    let png = picture(Some(&a), &b).expect("a picture");
    let both = tiny_skia::Pixmap::decode_png(&png).unwrap();
    let alone = tiny_skia::Pixmap::decode_png(&picture(None, &b).unwrap()).unwrap();
    assert!(
        both.width() > alone.width(),
        "before and after, side by side"
    );
    assert!(
        picture(Some(&a), &a).is_none(),
        "nothing changed, nothing to show"
    );
}

/// A design read from its files, against the same one after an edit somewhere else in it.
#[test]
fn a_layer_nobody_touched_is_not_a_change() {
    let project = landing();
    let point = save(&project, "").unwrap();
    let design = project.loki().design(&point).unwrap();
    let mut session = figcraft_engine::Session::with_document(design.clone());
    let layer = serde_json::json!({"type": "rectangle", "name": "New", "width": 9, "height": 9});
    session.execute("node.create", &layer).unwrap();
    assert_eq!(
        changes_in_words(&design, session.doc().unwrap()),
        "Added New"
    );
}
