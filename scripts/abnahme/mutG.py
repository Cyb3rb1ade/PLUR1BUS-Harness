"""Counter-checks of fb71768180: entries and records that nobody came back for."""
from lauf import main

P = 'stuck_plan::'
START = 'a_start_takes_up_entries_that_nobody_embedded'
MUT = [
 ('eintraege-wecken-nicht', 'rpc/engine_capture.rs', 'if records || plans() || entries() {', 'if records || plans() || (false && entries()) {', P, START),
 ('plan-ohne-aufrufer', 'neo/capture_journal.rs', '            &caller,\n        )?;\n', '            &{ let _ = caller; Json::Null },\n        )?;\n', P, START),
 ('nicht-aufgenommen', 'capture/pipeline_capture.rs', '        if self.entries_open.load(SeqCst) {\n', '        if false && self.entries_open.load(SeqCst) {\n', P, START),
 ('haken-reicht-nichts-weiter', 'rpc/engine_capture.rs', '        self.hook.waiting_callers(cancel)\n', '        let _ = cancel; Ok(Vec::new())\n', P, START),
 ('versuche-warten', 'capture/pipeline_capture.rs', '&& !lock(&self.waits).contains(&waiting_name(&record)))', '&& (true || lock(&self.waits).contains(&waiting_name(&record))))', P, 'a_record_with_earlier_attempts_goes_on_once_the_host_is_back'),
 ('alte-versuche-zaehlen', 'capture/admission_io.rs', '        if !record.own_attempts {\n', '        if false && !record.own_attempts {\n', P, 'attempts_that_an_earlier_version_counted_do_not_use_a_record_up'),
 ('beendet-ohne-einbetten', 'capture/pipeline_capture.rs', '            neo_started = admission.record.neo_done;\n', '            neo_started = false;\n', P, 'a_turn_finished_after_its_card_gets_its_vectors'),
]
main(MUT, 'mutG')
