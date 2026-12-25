//! The readable form.

use std::fmt::Write;

use super::{id_of, survey::Survey, Change, Counts, Step, View};

/// `12 private cards, 1 reminder`, or that there is nothing.
fn counted(counts: Counts) -> String {
    let mut parts = Vec::new();
    for (count, one, many) in [
        (counts.private, "private card", "private cards"),
        (counts.shared, "shared card", "shared cards"),
        (counts.reminders, "reminder", "reminders"),
        (counts.journal, "journal line", "journal lines"),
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

pub(super) fn show(file: &str, views: &[View], unreadable: u64, paths: bool) -> String {
    let mut out = String::new();
    match file {
        "gone" => out.push_str("The key file is gone, but notes say that there was one: the engine refuses every request that needs a workspace.\n\n"),
        "unusable" => out.push_str("The key file cannot be used: the engine refuses every request that needs a workspace.\n\n"),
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
    if unreadable > 0 {
        let _ = writeln!(
            out,
            "{unreadable} tables or files could not be read; the numbers are incomplete"
        );
    }
    out.trim_end().to_owned()
}

pub(super) fn change(change: &Change, survey: &Survey, applied: bool, paths: bool) -> String {
    if !change.pending {
        return format!("nothing to change for {}", change.agent);
    }
    let mut out = String::new();
    for step in &change.steps {
        one(&mut out, step, survey, paths);
    }
    if change.steps.is_empty() {
        let _ = writeln!(
            out,
            "{}: the key stays the same; only the key file and the notes are completed",
            change.agent
        );
    }
    let shared = change
        .after
        .fixed(&change.agent)
        .map(|fixed| fixed.shared_with.join(", "));
    if let Some(shared) = shared.filter(|shared| !shared.is_empty()) {
        let _ = writeln!(
            out,
            "{} shares the workspace with {shared}: all of them see its shared cards",
            change.agent
        );
    }
    if change.action == "clear" {
        out.push_str("at its next start the engine looks for earlier keys again\n");
    }
    if change.unreadable > 0 {
        let _ = writeln!(out, "{} unfinished captures cannot be read; they may be of these agents and are not finished either way", change.unreadable);
    }
    if applied {
        out.push_str("done\n");
        for command in &change.undo {
            let _ = writeln!(out, "to undo: {command}");
        }
    }
    out.trim_end().to_owned()
}

fn one(out: &mut String, step: &Step, survey: &Survey, paths: bool) {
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
        "  now    {}\n         {}",
        named(&step.from, paths),
        side(&step.from)
    );
    let _ = writeln!(
        out,
        "  then   {}\n         {}",
        named(&step.to, paths),
        side(&step.to)
    );
    out.push_str("  private cards stay readable under both\n");
    if step.keep_off {
        out.push_str("  automatic capture is off and stays off\n");
    }
    if step.locked {
        out.push_str("  recall is refused before and after: a plugin wrote these tables, and the engine does not read them yet\n");
    }
}
