"""Abnahme-Kopie von mutF: Liste unveraendert, Ablauf in lauf.py."""
from lauf import main

P = 'stuck_plan::'
MUT = [
 # part 2
 ('beiseite-grundlauf', None, None, None, 'set_aside_tests::', None),
 ('verbraucht-weg', 'capture/pipeline_capture.rs', '        let closed = if kept {\n', '        let closed = if false && kept {\n', 'set_aside_tests::', 'a_record_that_used_up_its_attempts_is_set_aside_and_told'),
 ('nie-ablaufen', 'capture/admission.rs', '            if at.is_some_and(|at| expired(at, now_ms)) {\n', '            if false && at.is_some_and(|at| expired(at, now_ms)) {\n', 'set_aside_tests::', 'a_record_that_used_up_its_attempts_is_set_aside_and_told'),
 ('forget-erreicht-nicht', 'capture/admission.rs', '                Ok(Some(record)) if is_forgotten(base, &record)? => {\n', '                Ok(Some(record)) if false && is_forgotten(base, &record)? => {\n', 'set_aside_tests::', 'a_forgotten_message_does_not_stay_in_what_was_set_aside'),
 ('abgelehnt-weg', 'capture/pipeline_capture.rs', '                        if !self.neo_has(&admission.record) && !NOT_FOR_NEO.contains(&reason) {\n', '                        if false && !self.neo_has(&admission.record) && !NOT_FOR_NEO.contains(&reason) {\n', 'set_aside_tests::', 'a_turn_that_was_set_aside_can_be_delivered_again'),
 ('ohne-karte-fertig', 'capture/pipeline_capture.rs', '        if bare && self.neo_has(&admission.record) {\n', '        if bare {\n', 'set_aside_tests::', 'a_turn_without_a_card_waits_for_neo_too'),
 ('abbruch-verliert', 'capture/pipeline_capture.rs', 'Ok(owes(&admission.record) || (in_neo', 'Ok(false && owes(&admission.record) || (in_neo', 'set_aside_tests::', 'a_caller_that_gives_up_after_the_card_leaves_neo_its_message'),
 ('neo-hat-ihn-akte-weg', 'capture/pipeline_capture.rs', 'close(&admission, admission.in_neo);', 'close(&admission, false);', 'a_turn_cut_off_after_neo_has_it_is_said_there_once', 'a_turn_cut_off_after_neo_has_it_is_said_there_once'),
 ('offener-plan-akte-weg', 'capture/pipeline_capture.rs', 'Err(error) => failure::held_up(error) || failure::interrupted(error, cancelled),', 'Err(error) => false && (failure::held_up(error) || failure::interrupted(error, cancelled)),', 'a_turn_cut_off_after_neo_has_it_is_said_there_once', 'a_turn_cut_off_after_neo_has_it_is_said_there_once'),
 ('stehen-ungemeldet', 'neo/check.rs', '    let old = |at: i64| now_ms.saturating_sub(at) >= STILL_MS;\n', '    let old = |at: i64| now_ms.saturating_sub(at) >= STILL_MS * 100;\n', 'set_aside_tests::', 'a_neo_that_does_not_go_on_is_told_after_ten_minutes'),
 ('jedes-mal-gemeldet', 'capture/logging.rs', '        if new {\n            told.push(', '        let new = true;\n        if new {\n            told.push(', 'stuck_plan::', 'a_host_that_stays_away_makes_no_tight_loop_and_no_full_log'),
 ('volles-journal-ungemeldet', 'neo/check.rs', '        if size < FULL_BYTES && rows < FULL_ROWS {\n', '        if size < FULL_BYTES || rows < FULL_ROWS {\n', 'neo::check::', 'a_journal_is_told_before_it_is_full'),
 # append history, only on claude/append-history-ende
 ('historie-grundlauf', 'neo/append_history_limits.rs', '//! How long and how much', '//! How long and how much', 'append_history::', None),
 ('jung-geht-mit', 'neo/append_history_limits.rs', '            if (is_young && !young)\n', '            if (false && is_young && !young)\n', 'append_history::', 'the_oldest_go_and_none_that_is_young'),
 ('nie-kuerzen', 'neo/append_history_limits.rs', '    all.sort_by_key(', '    if now_ms > 0 { return done; }\n    all.sort_by_key(', 'append_history::', 'a_list_goes_down_to_its_bound_and_not_further'),
 ('nicht-die-aeltesten', 'neo/append_history_limits.rs', '    all.sort_by_key(|one| (one.said, one.list, one.at));\n', '    all.sort_by_key(|one| (std::cmp::Reverse(one.said), one.list, one.at));\n', 'append_history::', 'the_bytes_of_all_lists_have_a_bound_together'),
 ('keine-harte-grenze', 'neo/append_history_limits.rs', ', (true, MOST_ENTRIES, MOST_BYTES)]', ', (true, usize::MAX, usize::MAX)]', 'append_history::', 'only_young_evidence_goes_before_the_file_is_full'),
 ('byte-grenze-weg', 'neo/append_history_limits.rs', '(false, ENTRIES, BYTES)', '(false, ENTRIES, usize::MAX)', 'append_history::', 'the_bytes_of_all_lists_have_a_bound_together'),
 ('warteschlange-belegt', 'neo/append_history.rs', '    if index == QUEUE {\n', '    if false && index == QUEUE {\n', 'the_embedding_queue_leaves_no_evidence', 'the_embedding_queue_leaves_no_evidence'),
 ('erinnerung-statt-datei', 'neo/append_history_offsets.rs', '        Some(memo) if document.as_deref() == Some(memo.output.as_slice()) => Ok(memo),\n', '        Some(memo) => Ok(memo),\n', 'a_dedupe_history_from_another_writer_is_kept', 'a_dedupe_history_from_another_writer_is_kept'),
]
main(MUT, 'mutF')
