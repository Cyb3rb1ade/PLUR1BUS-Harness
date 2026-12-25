//! The readable form.

use std::fmt::Write;

use super::{id_of, survey::Survey, Change, Counts, Repair, Step, View};

/// `12 private cards, 1 reminder`, or that there is nothing.
fn counted(counts: Counts) -> String {
    let mut parts = Vec::new();
    for (count, one, many) in [
        (counts.private, "private card", "private cards"),
        (counts.shared, "shared card", "shared cards"),
        (counts.reminders, "reminder", "reminders"),
        (counts.journal, "journal line", "journal lines"),
        (counts.files.knowledge, "knowledge file", "knowledge files"),
        (counts.files.voice, "style profile", "style profiles"),
        (
            counts.files.skills,
            "file of skill proposals",
            "files of skill proposals",
        ),
        (counts.files.mood, "mood file", "mood files"),
        (
            counts.waiting,
            "conversation waiting for its episode",
            "conversations waiting for their episode",
        ),
        (counts.open, "unfinished capture", "unfinished captures"),
        (counts.sessions, "session state", "session states"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {}", if count == 1 { one } else { many }));
        }
    }
    if parts.is_empty() {
        "nothing filed under it".into()
    } else {
        parts.join(", ")
    }
}

/// The id and, where it may be shown, what it stands for.
fn named(key: &str, paths: bool) -> String {
    let id = id_of(key);
    if !paths {
        return id;
    }
    let text = key.strip_prefix("workspace-dir:v1:").unwrap_or(key);
    // The key comes from the store.
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    format!("{id}  {text}")
}

pub(super) fn show(file: &str, views: &[View], survey: &Survey, paths: bool) -> String {
    let mut out = String::new();
    match file {
        "gone" => out.push_str("The key file is gone, but notes say that there was one: the engine refuses every request that needs a workspace. `plur1bus memory workspace-key repair` puts it back.\n\n"),
        "unusable" => out.push_str("The key file cannot be used: the engine refuses every request that needs a workspace. `plur1bus memory workspace-key repair` puts it right.\n\n"),
        _ => {}
    }
    for view in views {
        let _ = writeln!(out, "{}", view.agent);
        match &view.fixed {
            Some((key, given, shared)) => {
                let origin = if *given {
                    "set by command"
                } else {
                    "recorded by the engine"
                };
                let _ = write!(out, "  keeps {} ({origin}", id_of(key));
                if !shared.is_empty() {
                    let _ = write!(out, ", shared with {}", shared.join(", "));
                }
                out.push_str(")\n");
            }
            None => out.push_str("  keeps no key; its directory decides\n"),
        }
        if view.contradicted {
            out.push_str(
                "  the key file and the agent's note disagree: the engine refuses this agent\n",
            );
        }
        for (key, under) in &view.keys {
            let _ = writeln!(out, "  {}", named(key, paths));
            if *key == view.directory {
                out.push_str("      its directory\n");
            }
            let _ = writeln!(out, "      {}", counted(under.counts));
            let shared = under.workspace.as_ref();
            if let Some((cards, others)) = shared.filter(|(_, others)| !others.is_empty()) {
                let _ = writeln!(
                    out,
                    "      {cards} shared cards in all, also from {}",
                    others.join(", ")
                );
            }
            if under.counts.capture_off {
                out.push_str("      automatic capture is switched off\n");
            }
        }
        if view.without_key > 0 {
            let _ = writeln!(
                out,
                "  {} private cards name no workspace; the agent reads them under any key",
                view.without_key
            );
        }
        out.push('\n');
    }
    if views.is_empty() {
        out.push_str("no agents\n");
    }
    incomplete(&mut out, survey);
    out.trim_end().to_owned()
}

/// What the numbers leave out.
fn incomplete(out: &mut String, survey: &Survey) {
    if survey.unassigned > 0 {
        let _ = writeln!(
            out,
            "not in these numbers: {} with personal files (knowledge, style, skill proposals) of a person or a workspace that nothing else in the store names",
            if survey.unassigned == 1 {
                "1 folder".to_owned()
            } else {
                format!("{} folders", survey.unassigned)
            }
        );
    }
    if survey.unreadable > 0 {
        let _ = writeln!(
            out,
            "{} tables or files could not be read; the numbers are incomplete",
            survey.unreadable
        );
    }
}

pub(super) fn change(change: &Change, survey: &Survey, applied: bool, paths: bool) -> String {
    let mut out = String::new();
    match (&change.repair, &change.agent) {
        (Some(repair), _) => repaired(&mut out, change, repair, survey, paths),
        (None, agent) => {
            let agent = agent.as_deref().unwrap_or_default();
            if !change.pending {
                return format!("nothing to change for {agent}");
            }
            for step in &change.steps {
                one(&mut out, step, survey, paths, ["now", "then"]);
            }
            if change.steps.is_empty() {
                let _ = writeln!(
                    out,
                    "{agent}: the key stays the same; only the key file and the notes are completed"
                );
            }
            shares(&mut out, change, agent);
        }
    }
    if change.action == "clear" {
        out.push_str("at its next start the engine looks for earlier keys again\n");
    }
    if change.unreadable > 0 {
        let _ = writeln!(out, "{} unfinished captures cannot be read; they may be of these agents and are not finished either way", change.unreadable);
    }
    if change.pending && !change.steps.is_empty() {
        incomplete(&mut out, survey);
    }
    if applied {
        out.push_str("done\n");
        for command in &change.undo {
            let _ = writeln!(out, "to undo: {command}");
        }
    }
    out.trim_end().to_owned()
}

fn shares(out: &mut String, change: &Change, agent: &str) {
    let fixed = change.after.fixed(agent);
    let shared = fixed.map(|fixed| fixed.shared_with.join(", "));
    if let Some(shared) = shared.filter(|shared| !shared.is_empty()) {
        let _ = writeln!(
            out,
            "{agent} shares the workspace with {shared}: all of them see its shared cards"
        );
    }
}

fn repaired(out: &mut String, change: &Change, repair: &Repair, survey: &Survey, paths: bool) {
    if !change.pending {
        out.push_str("the key file and the notes agree; there is nothing to repair\n");
    }
    for step in change.steps.iter().filter(|_| change.pending) {
        one(out, step, survey, paths, ["not", "but"]);
    }
    for agent in repair.kept.iter().filter(|_| change.pending) {
        let decided = change.steps.iter().any(|step| step.agent == *agent);
        if let Some(fixed) = change.after.fixed(agent).filter(|_| !decided) {
            let counts = counted(survey.counts(agent, fixed.key));
            let key = named(fixed.key, paths);
            let _ = writeln!(out, "{agent}\n  keeps  {key}\n         {counts}");
        }
        shares(out, change, agent);
    }
    if !repair.waiting.is_empty() && change.pending {
        let _ = writeln!(
            out,
            "unfinished captures of {}: those made under the key that is given up are dropped at the next start",
            repair.waiting.join(", ")
        );
    }
    for agent in &repair.unknown {
        let _ = writeln!(
            out,
            "{agent}: its note cannot be read and the file does not name it, so nobody can tell its key; the engine goes on refusing it until you clear it (plur1bus memory workspace-key clear --agent {agent}) and set the right one"
        );
    }
    if !repair.refused.is_empty() {
        let _ = writeln!(
            out,
            "the engine goes on refusing {}: the key of one agent is the directory of another; name them together with `set --share-with`, or `clear` one of them",
            repair.refused.join(", ")
        );
    }
}

/// `words`: what the two keys are called.
fn one(out: &mut String, step: &Step, survey: &Survey, paths: bool, words: [&str; 2]) {
    let side = |key: &str| {
        let mut text = counted(survey.counts(&step.agent, key));
        let pool = survey.pools.get(key).map_or(0, |pool| pool.cards);
        if pool > 0 {
            let _ = write!(text, "; {pool} shared cards in this workspace in all");
        }
        text
    };
    let _ = writeln!(out, "{}", step.agent);
    let _ = writeln!(
        out,
        "  {:<6} {}\n         {}",
        words[0],
        named(&step.from, paths),
        side(&step.from)
    );
    let _ = writeln!(
        out,
        "  {:<6} {}\n         {}",
        words[1],
        named(&step.to, paths),
        side(&step.to)
    );
    out.push_str("  private cards stay readable under both\n");
    let given_up = survey.counts(&step.agent, &step.from);
    let files = given_up.files.total();
    if files > 0 {
        let only = Counts {
            files: given_up.files,
            ..Counts::default()
        };
        let what = if files == 1 {
            "1 personal file under the key that is given up is".to_owned()
        } else {
            format!("{files} personal files under the key that is given up are")
        };
        let _ = writeln!(
            out,
            "  {what} no longer read ({}); nothing is deleted, and the way back brings it back",
            counted(only)
        );
    }
    if given_up.waiting > 0 {
        let only = Counts {
            waiting: given_up.waiting,
            ..Counts::default()
        };
        let _ = writeln!(
            out,
            "  under the key that is given up: {}; there will be none",
            counted(only)
        );
    }
    if step.keep_off {
        out.push_str("  automatic capture is off and stays off\n");
    }
    if step.locked {
        out.push_str("  recall is refused before and after: a plugin wrote these tables, and the engine does not read them yet\n");
    }
}
