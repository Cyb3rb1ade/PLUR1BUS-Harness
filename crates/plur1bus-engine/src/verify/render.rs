//! The readable form of a verification. Counts, names and states only.

use super::{
    compare::Comparison,
    compare::Pair,
    inventory::{Deletions, Inventory, LostVerdicts, StoreEntry},
    Verdict,
};
use std::fmt::Write;

fn taken_over(out: &mut String, deletions: &Deletions) {
    let state = match deletions.state {
        "yes" => "deletion records and verdicts of the old store: taken over",
        "no" => "deletion records and verdicts of the old store: NOT taken over; run `plur1bus import deletions`",
        "incomplete" => "deletion records and verdicts of the old store: taken over once, and not all of it is here now; run `plur1bus import deletions`",
        _ => "",
    };
    if !state.is_empty() {
        let _ = writeln!(out, "  {state}");
    }
    if deletions.state != "no" && !deletions.tables.is_empty() {
        let _ = writeln!(out, "      not for: {}", deletions.tables.join(", "));
    }
}

/// What a damaged file of verdicts costs, and what can be done. The same for the old store and the new one.
fn lost_verdicts(out: &mut String, lost: &LostVerdicts) {
    let _ = writeln!(
        out,
        "  verdicts about private cards (_sensitivity/verdicts.jsonl): damaged"
    );
    let mut line = |text: String| {
        let _ = writeln!(out, "      {text}");
    };
    if lost.unreadable {
        line("the file cannot be read, so no card leaves its chat".into());
    }
    if lost.cards > 0 {
        line(format!(
            "lines about single cards: {}; each of these cards stays in its chat until it is judged again",
            lost.cards
        ));
    }
    if lost.naming_no_card > 0 {
        line(format!(
            "lines that name no card: {}; every card without a verdict of its own stays in its chat until it is judged again",
            lost.naming_no_card
        ));
    }
    line(
        "put the file of the old store back from a backup, import again and run `plur1bus import deletions`; without a backup nothing else has to be done, in its own chat every card is found as before"
            .into(),
    );
}

/// How the recall of the plugin's cards is opened, as far as it is still to do. Not said of a source.
fn way_to_recall(out: &mut String, tree: &Inventory) {
    let plugin = |store: &StoreEntry| !store.facts.columns.plugin.is_empty();
    let Some(deletions) = &tree.deletions_taken_over else {
        return;
    };
    if !tree.stores.iter().any(plugin) {
        return;
    }
    let mut steps = Vec::new();
    if !matches!(deletions.state, "yes" | "none-needed") {
        steps.push("plur1bus import deletions --apply");
    }
    steps.extend([
        "plur1bus memory chat-account show      (Telegram; then set --name <name> --bot <bot id> --apply)",
        "plur1bus config set engine.implementation rust --yes",
        "plur1bus config set engine.recall.contextWeighting.recall imported --yes",
    ]);
    let _ = writeln!(
        out,
        "  so that people find the cards of their own direct chats again, unless it is done (with the core stopped):\n    {}",
        steps.join("\n    ")
    );
}

fn tree(out: &mut String, title: &str, tree: &Inventory) {
    let _ = writeln!(out, "{title}: {}", tree.root);
    if tree.stores.is_empty() {
        let _ = writeln!(out, "  no memory store found");
    }
    for store in &tree.stores {
        let facts = &store.facts;
        let _ = write!(out, "  {}  {}", store.store_id, facts.status);
        if let Some(rows) = facts.rows {
            let _ = write!(
                out,
                "  rows {} (active {}, archived {}, superseded {}, deleted {}, other {})",
                rows.physical,
                rows.active,
                rows.archived,
                rows.superseded,
                rows.deleted,
                rows.other
            );
        }
        if store.layout != "flat" {
            let _ = write!(out, "  [{} layout: not copied by import]", store.layout);
        }
        let _ = writeln!(out);
        let identity = &facts.embedding_identity;
        let dimension = facts
            .vector_dimension
            .map_or_else(|| "?".to_owned(), |d| d.to_string());
        let _ = match (&identity.provider, &identity.model) {
            (Some(provider), Some(model)) => writeln!(
                out,
                "      embedding {provider} / {model}, {dimension} dimensions"
            ),
            _ => writeln!(
                out,
                "      embedding identity {}, {dimension} dimensions",
                identity.state
            ),
        };
        let columns = &facts.columns;
        if facts.rows.is_some() {
            let _ = writeln!(
                out,
                "      columns: {} known ({} from the plugin), {} unknown",
                columns.known,
                columns.plugin.len(),
                columns.unknown.len()
            );
        }
        if !columns.own.is_empty() {
            let _ = writeln!(
                out,
                "      origin of new cards recorded ({} columns of the Harness)",
                columns.own.len()
            );
        }
        if !columns.appended.is_empty() {
            let _ = writeln!(
                out,
                "      grown form: {} baseline columns appended by an older plugin version",
                columns.appended.len()
            );
        }
        if !columns.whole_numbers_only.is_empty() {
            let _ = writeln!(
                out,
                "      {}: stored in whole days, a fraction is rounded to whole days (at least 1)",
                columns.whole_numbers_only.join(", ")
            );
        }
        if facts.remedy.is_some() {
            let _ = writeln!(
                out,
                "      missing columns: open this store once for writing with the current plugin \
                 (7.29.3), which appends them, then verify again"
            );
        }
        if !columns.unknown.is_empty() {
            let _ = writeln!(out, "      unknown columns: {}", columns.unknown.join(", "));
        }
        for mismatch in &columns.mismatched {
            let _ = write!(
                out,
                "      column {}: {}",
                mismatch.column, mismatch.problem
            );
            if let Some(expected) = &mismatch.expected {
                let found = mismatch.found.as_deref().unwrap_or("nothing");
                let _ = write!(out, " (expected {expected}, found {found})");
            }
            let _ = writeln!(out);
        }
        if !columns.plugin.is_empty() {
            let _ = writeln!(
                out,
                "      a plugin wrote this table: the Rust engine refuses it (native-recall-origin-unverified), but for the recall of people in their own direct chats, once that is opened"
            );
        }
    }
    for tombstones in &tree.tombstones {
        let _ = write!(
            out,
            "  deletion records of {}: {}",
            tombstones.agent_id, tombstones.records
        );
        if tombstones.unreadable_lines > 0 {
            let _ = write!(out, " ({} unreadable lines)", tombstones.unreadable_lines);
        }
        let _ = writeln!(out);
    }
    if let Some(deletions) = &tree.deletions_taken_over {
        taken_over(out, deletions);
    }
    if let Some(lost) = &tree.lost_verdicts {
        lost_verdicts(out, lost);
    }
    way_to_recall(out, tree);
    let here = tree.deletions_taken_over.as_ref();
    let taken = here.is_some_and(|deletions| deletions.state == "yes");
    let _ = writeln!(
        out,
        "  companion data that `plur1bus import` does NOT take over:"
    );
    for item in &tree.not_carried_by_import {
        // `plur1bus import deletions` did.
        if taken && matches!(item.kind, "tombstones" | "sensitivity-verdicts") {
            continue;
        }
        if !item.inspected {
            let _ = writeln!(out, "    {}: not inspected (give --workspace)", item.kind);
            continue;
        }
        let _ = write!(
            out,
            "    {}: files {}, bytes {}",
            item.kind, item.files, item.bytes
        );
        if let Some(records) = item.records {
            let _ = write!(out, ", records {records}");
        }
        let _ = writeln!(out);
    }
    if !tree.unrecognised.is_empty() {
        let _ = writeln!(
            out,
            "  not recognised (not checked): {}",
            tree.unrecognised.join(", ")
        );
    }
}

fn pair(pair: Option<Pair>) -> String {
    pair.map_or_else(
        || "not compared".to_owned(),
        |p| format!("{}/{}", p.found, p.expected),
    )
}

fn comparison(out: &mut String, comparison: &Comparison) {
    let _ = writeln!(
        out,
        "Count comparison against {} (found/expected)",
        comparison.basis
    );
    for line in &comparison.stores {
        let _ = write!(
            out,
            "  {}  {}  active {}  physical {}",
            line.store_id,
            line.result,
            pair(line.active),
            pair(line.physical)
        );
        if line.imported_cards > 0 {
            let _ = write!(out, "  (including {} imported cards)", line.imported_cards);
        }
        let _ = writeln!(out);
    }
    for id in &comparison.extra {
        let _ = writeln!(out, "  {id}  only in the checked tree");
    }
    for id in &comparison.source_changed_since_import {
        let _ = writeln!(out, "  {id}  the source has changed since the import");
    }
    if !comparison.active_rows_compared {
        let _ = writeln!(
            out,
            "  Active rows were NOT compared: report.json records physical rows only. Give --against <source store> to accept the import."
        );
    }
}

pub(super) fn render(
    target: &Inventory,
    source: Option<&Inventory>,
    compared: Option<&Comparison>,
    verdict: Verdict,
) -> String {
    let mut out = String::new();
    tree(&mut out, "Checked tree", target);
    if let Some(source) = source {
        tree(&mut out, "Source tree", source);
    }
    if let Some(compared) = compared {
        comparison(&mut out, compared);
    }
    let _ = write!(out, "Result: {}", verdict.name());
    out
}
