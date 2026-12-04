// About's open actions (FR-002 of specs/006; T-238; docs/decisions/settings-ui.md "A — About"):
// the three shell commands of T-187 and the one map from their rejection to catalog ids.
// The UI never builds a path or URL: each command takes no argument and the shell decides.
import { invoke } from "@tauri-apps/api/core";
import type { MessageId } from "../i18n";

/** Opens the project's web page (`open_project_page`); rejects with the shell's `OpenError`. */
export function openProjectPage(): Promise<null> {
  return invoke<null>("open_project_page");
}

/** Opens THIRD-PARTY-NOTICES.txt (`open_third_party_notices`); rejects with the shell's `OpenError`. */
export function openThirdPartyNotices(): Promise<null> {
  return invoke<null>("open_third_party_notices");
}

/** Opens the logs folder (`open_logs_folder`); rejects with the shell's `OpenError`. */
export function openLogsFolder(): Promise<null> {
  return invoke<null>("open_logs_folder");
}

/** Which About button an open failure belongs to. */
export type OpenKind = "logs" | "notices" | "project";

// The closed reason sets of core's i18n (`logs_reason.*`, `open_reason.*`); the last entry
// of each is the fallback for anything outside the set.
const LOGS_REASONS = [
  "logs_reason.disk_full",
  "logs_reason.not_a_directory",
  "logs_reason.permission_denied",
  "logs_reason.other",
] as const satisfies readonly MessageId[];

const OPEN_REASONS = [
  "open_reason.access_denied",
  "open_reason.no_app",
  "open_reason.not_found",
  "open_reason.other",
] as const satisfies readonly MessageId[];

const BY_KIND: Readonly<Record<OpenKind, { id: MessageId; reasons: readonly MessageId[]; other: MessageId }>> = {
  logs: { id: "error.open_logs_folder", reasons: LOGS_REASONS, other: "logs_reason.other" },
  notices: { id: "error.open_notices", reasons: OPEN_REASONS, other: "open_reason.other" },
  project: { id: "error.open_url", reasons: OPEN_REASONS, other: "open_reason.other" },
};

/**
 * The catalog ids of a failed open: `id` is fixed per button (its text has `{reason}`),
 * `reason` is the `OpenError`'s reason when it is in that button's closed set, else the
 * set's `.other` (an unknown reason, a rejection that is not an `OpenError`, an ACL or IPC
 * failure). The rejection's own text is never returned.
 */
export function openErrorMessage(kind: OpenKind, rejection: unknown): { id: MessageId; reason: MessageId } {
  const { id, reasons, other } = BY_KIND[kind];
  if (typeof rejection === "object" && rejection !== null && (rejection as { code?: unknown }).code === "cannot_open") {
    const reason = (rejection as { reason?: unknown }).reason;
    const known = reasons.find((r) => r === reason);
    if (known !== undefined) return { id, reason: known };
  }
  return { id, reason: other };
}
