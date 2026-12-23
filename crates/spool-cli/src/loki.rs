//! `spool-cli loki`: a project's branches, from the command line. See docs/11-loki.md.
//!
//! An agent needs one command, `loki start`. It gets a folder to edit, and whatever it does there
//! becomes save points on a branch of its own.

use std::time::Duration;

use figcraft_doc::Document;
use serde_json::{json, Value};
use spool_loki::{About, Changes, Loki, Point, PointId, Status};

use crate::args::{Args, Spec};
use crate::out::Out;
use crate::{CliError, CliResult};

const USAGE: &str =
    "loki <start|status|save|branch|switch|prune|regrow|log|compare|show> <project.spool> [name]";

pub const SPEC: Spec = Spec {
    values: &["by", "why", "at", "out"],
    flags: &[],
    aliases: &[("o", "out")],
};

pub fn run(out: &mut Out, a: &Args) -> CliResult<()> {
    let usage = |why: &str| CliError::Usage(format!("{why}: {USAGE}"));
    let (verb, project, name, other) = match a.positional.as_slice() {
        [verb, project] => (verb.as_str(), project, None, None),
        [verb, project, name] => (verb.as_str(), project, Some(name.as_str()), None),
        [verb, project, name, other] if verb == "compare" => {
            let (name, other) = (name.as_str(), other.as_str());
            (verb.as_str(), project, Some(name), Some(other))
        }
        _ => return Err(usage("too few or too many names")),
    };
    // An option that does nothing here is a mistake worth hearing about.
    let takes: &[&str] = match verb {
        "save" => &["by", "why"],
        "start" => &["by"],
        "branch" => &["at"],
        "compare" | "show" => &["out"],
        _ => &[],
    };
    if let Some((option, _)) = a.options.iter().find(|(o, _)| !takes.contains(&o.as_str())) {
        return Err(usage(&format!("loki {verb} does not take --{option}")));
    }
    let named = || name.ok_or_else(|| usage(&format!("loki {verb} needs a name")));
    let loki = Loki::open(project).map_err(failed)?;
    // What was done in the work folders, first: every answer below includes it.
    for made in loki.collect(Duration::ZERO).map_err(failed)? {
        let short = made.point.short().to_owned();
        out.note(&format!("saved the work on {} as {short}", made.branch));
    }
    match verb {
        "start" => {
            let work = loki.start(None, named()?, a.value("by")).map_err(failed)?;
            let text = [
                format!("Branch: {}", work.branch),
                format!("Work in: {}", work.folder.display()),
                "Edit the HTML, CSS and lamine.yaml there. Every change is kept by itself.".into(),
            ];
            say(out, &json!(work), &text);
        }
        "compare" => {
            let (from, to) = (design(&loki, Some(named()?))?, design(&loki, other)?);
            let words = spool_loki::changes_in_words(&from, &to);
            let layers: Vec<Value> = figcraft_engine::devcompare::compare_docs(&from, &to)
                .changes
                .iter()
                .map(|c| json!({"id": c.id, "name": c.name, "change": c.change}))
                .collect();
            let picture = spool_loki::picture(Some(&from), &to);
            let file = write_picture(a.value("out"), picture)?;
            let mut text = vec![words.clone()];
            if let Some(file) = &file {
                text.push(format!("{file}: before on the left, after on the right"));
                text.push("Green is added, red is removed, amber is changed".to_owned());
            }
            let data = json!({"summary": words, "layers": layers, "picture": file});
            say(out, &data, &text);
        }
        "show" => {
            let to = a.value("out");
            let to = to.ok_or_else(|| usage("loki show needs --out"))?;
            let picture = spool_loki::picture(None, &design(&loki, name)?);
            let file = write_picture(Some(to), picture)?;
            let text = file.clone();
            let text = text.unwrap_or_else(|| "There is nothing to draw".to_owned());
            say(out, &json!({ "picture": file }), &[text]);
        }
        "status" if name.is_none() => {
            let status = loki.status().map_err(failed)?;
            say(out, &json!(status), &status_text(status.as_ref()));
        }
        "save" => {
            let about = About {
                // Without one it is named after what changed.
                name: name.unwrap_or_default().to_owned(),
                by: a.value("by").map(str::to_owned),
                why: a.value("why").map(str::to_owned),
                ..About::default()
            };
            let made = loki.save(&about).map_err(failed)?;
            let newest = loki.log(None).map_err(failed)?;
            let text = match (&made, newest.first()) {
                (Some(id), Some((_, point))) => format!("Saved {} as {}", point.name, id.short()),
                _ => "Nothing has changed since the last save point".to_owned(),
            };
            say(out, &json!({ "saved": made }), &[text]);
        }
        "branch" => {
            let at = a.value("at").map(|at| loki.find(at)).transpose();
            let tip = loki
                .branch(named()?, at.map_err(failed)?.as_ref())
                .map_err(failed)?;
            let text = format!("Branched {} from {}", named()?.trim(), tip.short());
            say(
                out,
                &json!({ "branch": named()?.trim(), "tip": tip }),
                &[text],
            );
        }
        "switch" => {
            let saved = loki.switch(named()?).map_err(failed)?;
            let mut text = vec![format!("The project folder now holds {}", named()?)];
            if let Some(id) = &saved {
                text.insert(0, format!("Kept your unsaved changes as {}", id.short()));
            }
            say(out, &json!({ "current": named()?, "saved": saved }), &text);
        }
        "prune" => {
            loki.prune(named()?).map_err(failed)?;
            let text = format!("Pruned {0}. `loki regrow` brings it back", named()?);
            say(out, &json!({ "pruned": named()? }), &[text]);
        }
        "regrow" => {
            loki.regrow(named()?).map_err(failed)?;
            say(
                out,
                &json!({ "regrown": named()? }),
                &[format!("Regrew {}", named()?)],
            );
        }
        "log" => {
            let points = loki.log(name).map_err(failed)?;
            let data: Vec<Value> = points.iter().map(point_json).collect();
            let mut text: Vec<String> = points.iter().map(point_text).collect();
            if text.is_empty() {
                text.push("No save points yet".to_owned());
            }
            say(out, &Value::Array(data), &text);
        }
        _ => return Err(usage(&format!("loki does not take `{verb}` like that"))),
    }
    out.check()
}

fn failed(error: spool_loki::Error) -> CliError {
    CliError::Failed(error.to_string())
}

/// The design of a branch or a save point, or of the branch the project folder holds.
fn design(loki: &Loki, name: Option<&str>) -> CliResult<Document> {
    // A project names no font until its author does, and is then drawn in the system's.
    figcraft_text::scan_system_fonts_on_demand();
    let status = loki.status().map_err(failed)?;
    let status = status.ok_or_else(|| CliError::Failed("there are no save points yet".into()))?;
    let name = name.unwrap_or(&status.current);
    let id = match status.branches.get(name) {
        Some(branch) => branch.tip.clone(),
        None => loki.find(name).map_err(|_| {
            CliError::Failed(format!(
                "there is no branch or save point called \"{name}\""
            ))
        })?,
    };
    loki.design(&id).map_err(failed)
}

/// Write a picture where `--out` says. Nothing is written, and that is no failure, when there is
/// nothing to see.
fn write_picture(out: Option<&str>, picture: Option<Vec<u8>>) -> CliResult<Option<String>> {
    let (Some(out), Some(picture)) = (out, picture) else {
        return Ok(None);
    };
    crate::document::write_atomic(std::path::Path::new(out), &picture)?;
    Ok(Some(out.to_owned()))
}

/// JSON for programs, or lines for people.
fn say(out: &mut Out, data: &Value, text: &[String]) {
    if out.json() {
        out.data(data);
    }
    for line in text {
        out.text(line);
    }
}

fn status_text(status: Option<&Status>) -> Vec<String> {
    let Some(status) = status else {
        return vec!["No save points yet. `loki save` makes the first".to_owned()];
    };
    let mut text = Vec::new();
    for (name, branch) in &status.branches {
        let mark = if *name == status.current { "*" } else { " " };
        let pruned = if branch.pruned { "  (pruned)" } else { "" };
        let by = branch.by.as_ref().map(|by| format!("  by {by}"));
        let by = by.unwrap_or_default();
        text.push(format!("{mark} {name}  {}{by}{pruned}", branch.tip.short()));
    }
    let Changes {
        added,
        changed,
        removed,
    } = &status.changes;
    if status.changes.is_empty() {
        text.push("No changes since the last save point".to_owned());
    }
    for (what, files) in [("added", added), ("changed", changed), ("removed", removed)] {
        text.extend(files.iter().map(|file| format!("  {what}: {file}")));
    }
    let links = status.not_stored.iter();
    text.extend(links.map(|link| format!("  not stored (a link): {link}")));
    text
}

fn point_json((id, point): &(PointId, Point)) -> Value {
    json!({
        "id": id,
        "name": point.name,
        "time": point.time,
        "by": point.by,
        "why": point.why,
        "auto": point.auto,
        "parents": point.parents,
        "files": point.files.len(),
    })
}

fn point_text((id, point): &(PointId, Point)) -> String {
    let by = point.by.as_ref().map(|by| format!("  by {by}"));
    let why = point.why.as_ref().map(|why| format!("  ({why})"));
    format!(
        "{}  {}{}{}",
        id.short(),
        point.name,
        by.unwrap_or_default(),
        why.unwrap_or_default()
    )
}
