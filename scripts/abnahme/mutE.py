"""Abnahme-Kopie von mutE: Liste unveraendert, Ablauf in lauf.py."""
from lauf import main

P = 'stuck_plan::'
MUT = [
 ('grundlauf', None, None, None, P, None),
 ('journal-wartet', 'neo/capture_journal.rs', '                self.cap_when_settled(&binding, &directory, cancel, &check)?;\n',
  '                let pending = binding.file.replace("native-capture-pending-", "native-embedding-pending-");\n                if super::episode_io::read(&directory, &pending, &binding.proof, cancel)?.is_some() { return Err(StoreError::Busy.into()); }\n                self.cap_when_settled(&binding, &directory, cancel, &check)?;\n', P, 'an_open_plan_does_not_hold_up_the_journal'),
 ('ende-braucht-host', 'neo/embedding_publication.rs', '        Err(EngineError::Host(HostError::Unavailable | HostError::Failed)) => Ok(()),\n', '        Err(EngineError::Host(HostError::Denied)) => Ok(()),\n', P, 'a_publication_whose_rows_are_written_needs_no_host_any_more'),
 ('fremder-plan-bleibt', 'neo/capture_hook.rs', '                if self.finish_beside(&context.workspace_key, cancel) =>', '                if false && self.finish_beside(&context.workspace_key, cancel) =>', P, 'a_plan_its_host_left_behind_costs_nobody_else_their_vectors'),
 ('host-weg-zaehlt', 'capture/failure.rs', 'EngineError::Store(StoreError::Busy) | EngineError::Host(HostError::Unavailable) => true,', 'EngineError::Store(StoreError::Busy) => true,', P, 'a_record_outlives_every_start_without_a_host'),
 ('busy-zaehlt', 'capture/failure.rs', 'EngineError::Store(StoreError::Busy) | EngineError::Host(HostError::Unavailable) => true,', 'EngineError::Host(HostError::Unavailable) => true,', 'failure::', 'waiting_a_missing_host_and_a_stop_are_no_attempts'),
 ('kein-nachlauf', 'capture/accept.rs', '                retry = Some(retry.map_or(soon, |at| at.min(soon)));\n', '                let _ = soon;\n', P, 'a_plan_is_finished_without_another_turn_once_the_host_is_back'),
 ('nachlauf-einmal', 'capture/accept.rs', '            retry = left.then(|| Instant::now() + wait);\n', '            retry = None;\n', P, 'a_record_is_finished_without_another_turn_once_the_host_is_back'),
 ('vektordatei-namenlos', 'neo/capture_recovery.rs', '            Ok(true) => embedding_vectors::withdraw(directory, &vectors, &|| Ok(())),\n', '            Ok(true) => Ok(()),\n', P, 'a_plan_given_up_halfway_leaves_a_usable_vector_file'),
 ('start-ohne-reste', 'rpc/engine.rs', '            engine_capture::ProcessCapture::resume(self, base);\n', '            let _ = base;\n', P, 'a_start_goes_on_with_what_was_left_behind'),
 ('einbetten-einmal', 'capture/pipeline_capture.rs', '            unfinished.ended(whose, again.then_some((turn, context)));\n', '            let _ = again; unfinished.ended(whose, None);\n', P, 'a_drain_without_a_host_runs_again_once_it_is_back'),
 ('zweiter-lauf-fertig', 'neo/capture_hook.rs', '            Ok(None) => Err(StoreError::Busy.into()),\n', '            Ok(None) => Ok(()),\n', P, 'a_drain_that_found_another_one_at_work_comes_back'),
 ('abbruch-ohne-einbetten', 'capture/pipeline_capture.rs', '            if cancel.is_cancelled() || turn.cancel.is_cancelled() {\n                // Nobody', '            if cancel.is_cancelled() || turn.cancel.is_cancelled() {\n                return result; // Nobody', P, 'a_turn_whose_caller_is_gone_still_gets_its_vectors'),
 ('kuerzen-nie', 'neo/capture_cap.rs', '        match self.cap(binding, dir, cancel, check) {\n', '        if binding.file.starts_with("native-") { return Ok(()); }\n        match self.cap(binding, dir, cancel, check) {\n', P, 'the_cap_that_waited_for_a_plan_runs_once_it_is_finished'),
]
main(MUT, 'mutE')
