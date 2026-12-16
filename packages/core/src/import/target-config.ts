// A projected import config retains only selected engine keys. Apply the same
// admission rule to the source object first, including the local rollback path.
import { inlineCaptureCredentialPath, inlineCaptureJsonPath } from "@plur1bus/config-schema";
import { ConfigInvalid } from "../config-load.ts";
import { ImportError } from "./types.ts";

function invalid(field: string): never {
  throw new ImportError("E_CONFIG_INVALID", "config-invalid", field);
}

export function checkTargetCapture(config: unknown, parsedText?: string): void {
  const field = inlineCaptureCredentialPath(config) ?? (parsedText && inlineCaptureJsonPath(parsedText));
  if (field) invalid(field);
}

export function checkTargetBytes(bytes: Buffer): void {
  let raw: unknown;
  // Snapshots also round-trip opaque legacy files. Only a parsed field is in scope.
  const text = bytes.toString("utf8");
  try { raw = JSON.parse(text); } catch { return; }
  checkTargetCapture(raw, text);
}

/** Keep ordinary target discovery fallback, without turning a refusal into a default engine. */
export function rethrowTargetRefusal(error: unknown): void {
  if (error instanceof ConfigInvalid && error.fieldOnly) invalid(error.message);
}
