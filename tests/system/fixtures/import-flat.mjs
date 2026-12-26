// What `plur1bus import` starts (PLUR1BUS_IMPORT_JS), with the flat embedder of the system tests in place of the model: the check
// whether a store fits embeds a few of its texts. Everything else is the importer as it ships (packages/core/src/import-bin.ts).
import { runImport } from "../../../packages/core/src/import/cli.ts";
import { flatTestInternals } from "../../../packages/core/test/helpers/flat-embedder.ts";

const envelope = await runImport(process.argv.slice(2), process.env, undefined, flatTestInternals());
process.stdout.write(`${JSON.stringify(envelope)}\n`, () => process.exit(envelope.exit ?? 0));
