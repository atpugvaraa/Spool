//! `spool-cli loki`: a project's branches, from the command line. See docs/11-loki.md.

use serde_json::{json, Value};
use spool_loki::{About, Changes, Loki, Point, PointId, Status};

use crate::args::{Args, Spec};
use crate::out::Out;
use crate::{CliError, CliResult};

const USAGE: &str = "loki <status|save|branch|switch|prune|regrow|log> <project.spool> [name]";

pub const SPEC: Spec = Spec {
    values: &["by", "why", "at"],
    flags: &[],
    aliases: &[],
};

pub fn run(out: &mut Out, a: &Args) -> CliResult<()> {
    let usage = |why: &str| CliError::Usage(format!("{why}: {USAGE}"));
    let (verb, project, name) = match a.positional.as_slice() {
        [verb, project] => (verb.as_str(), project, None),
        [verb, project, name] => (verb.as_str(), project, Some(name.as_str())),
        _ => {
            return Err(usage(
                "loki takes a command, a project and at most one name",
            ))
        }
    };
    // An option that does nothing here is a mistake worth hearing about.
    let takes: &[&str] = match verb {
        "save" => &["by", "why"],
        "branch" => &["at"],
        _ => &[],
    };
    if let Some((option, _)) = a.options.iter().find(|(o, _)| !takes.contains(&o.as_str())) {
        return Err(usage(&format!("loki {verb} does not take --{option}")));
    }
    let named = || name.ok_or_else(|| usage(&format!("loki {verb} needs a name")));
    let failed = |error: spool_loki::Error| CliError::Failed(error.to_string());
    let loki = Loki::open(project).map_err(failed)?;
    match verb {
        "status" if name.is_none() => {
            let status = loki.status().map_err(failed)?;
            say(out, &json!(status), &status_text(status.as_ref()));
        }
        "save" => {
            let about = About {
                name: named()?.to_owned(),
                by: a.value("by").map(str::to_owned),
                why: a.value("why").map(str::to_owned),
            };
            let made = loki.save(&about).map_err(failed)?;
            let text = match &made {
                Some(id) => format!("Saved {} as {}", about.name, id.short()),
                None => "Nothing has changed since the last save point".to_owned(),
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
            // The app keeps the document it opened: saving it would put the old branch back.
            out.note("if this project is open in Spool, reopen it before you save there");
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
        text.push(format!("{mark} {name}  {}{pruned}", branch.tip.short()));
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
