// Codex sign-in from the Admin app: response parsing and wording.
// Pure on purpose. Nothing here stores or logs a passphrase, code or link.

import { validatePassphrase, type Problem } from "./claude-sign-in";

export { validatePassphrase };

export const CODEX_STATES = [
  "idle",
  "starting",
  "awaiting_approval",
  "succeeded",
  "failed",
] as const;
export type CodexState = (typeof CODEX_STATES)[number];

export const CODEX_FAILURES = ["not_enabled", "expired", "failed"] as const;
export type CodexFailure = (typeof CODEX_FAILURES)[number];

/** The status answer never carries the link, code or any account detail. */
export interface CodexStatus {
  available: boolean;
  state: CodexState;
  failure: CodexFailure | null;
}

export interface DeviceCode {
  url: string;
  code: string;
}

export interface CodexProblem extends Problem {
  /** A page that explains the way out, shown as a link. */
  help?: { label: string; href: string };
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** Returns null when the body does not match the contract. */
export function parseCodexStatus(json: unknown): CodexStatus | null {
  if (!isObject(json)) return null;
  const { available, state, failure } = json;
  if (typeof available !== "boolean") return null;
  if (!CODEX_STATES.includes(state as CodexState)) return null;
  if (failure !== null && !CODEX_FAILURES.includes(failure as CodexFailure)) return null;
  return { available, state: state as CodexState, failure: failure as CodexFailure | null };
}

/** The verification link and one-time code. Only an https link is ever shown or opened. */
export function parseDeviceCode(json: unknown): DeviceCode | null {
  if (!isObject(json) || typeof json.url !== "string" || typeof json.code !== "string") return null;
  if (json.code.trim().length === 0) return null;
  try {
    return new URL(json.url).protocol === "https:" ? { url: json.url, code: json.code } : null;
  } catch {
    return null;
  }
}

export type LinkOutcome = { kind: "succeeded" } | { kind: "failed"; problem: CodexProblem };

/** Cancel ends the session as idle, unless the approval landed first: then it reports that outcome. */
export type CancelOutcome = { kind: "idle" } | LinkOutcome;

export function parseCodexCancel(json: unknown): CancelOutcome | null {
  if (!isObject(json)) return null;
  switch (json.state) {
    case "idle":
      return { kind: "idle" };
    case "succeeded":
      return { kind: "succeeded" };
    case "failed": {
      const failure = CODEX_FAILURES.find((known) => known === json.failure);
      return { kind: "failed", problem: failureProblem(failure ?? "failed") };
    }
    default:
      return null;
  }
}

// ---- wording ----

export const FALLBACK_COMMAND = "./scripts/auth.sh codex login";
export const DEVICE_CODE_HELP = {
  label: "Codex sign-in help",
  href: "https://developers.openai.com/codex/auth",
} as const;

const KEPT = " Your earlier Codex login still works.";

const FAILURE_TEXT: Record<CodexFailure, CodexProblem> = {
  not_enabled: {
    message:
      "Device-code login is turned off for this ChatGPT account. Enable it in ChatGPT Settings > Security, or ask the workspace admin, then start again." +
      KEPT,
    fallback: false,
    help: DEVICE_CODE_HELP,
  },
  expired: {
    message: "15 minutes passed without approval and the sign-in was closed. Start again." + KEPT,
    fallback: false,
  },
  failed: {
    message:
      "The sign-in could not finish. Sign in again, or use the terminal command if the Codex card does not recover.",
    fallback: true,
  },
};

export const failureProblem = (failure: CodexFailure): CodexProblem => FAILURE_TEXT[failure];

/** Wording for an error answer of start or cancel. */
export function errorProblem(status: number, code: string): CodexProblem {
  if (status === 0) return { message: "Cannot reach the server.", fallback: false };
  switch (code) {
    case "bad_passphrase":
      return { message: "Wrong passphrase.", fallback: false };
    case "unavailable":
      return { message: "No Sign-in passphrase is set up on the server.", fallback: false };
    case "busy":
      return {
        message: "A sign-in is already in progress. Cancel it, then start again.",
        fallback: false,
      };
    case "no_session":
      return { message: "No sign-in is waiting for approval. Start again.", fallback: false };
    case "invalid":
    case "invalid_json":
    case "invalid_body":
      return {
        message: "The server did not accept that input. Check it and try again.",
        fallback: false,
      };
    case "rate_limited":
      return { message: "Too many wrong passphrases.", fallback: false };
    case "not_enabled":
    case "failed":
      return FAILURE_TEXT[code];
    default:
      return { message: "The server could not do that." + KEPT, fallback: true };
  }
}

/** True when a start error means no session is left open on the server. */
export const startEnded = (code: string) => code === "not_enabled" || code === "failed";

// ---- panel view ----

/** What the panel itself is doing, kept in component state. */
export type Local =
  | { phase: "form" }
  | { phase: "starting" }
  | {
      phase: "link";
      url: string;
      code: string;
      /** ms since epoch when the session was last known open; only polls begun after this count. */
      since: number;
    }
  | { phase: "done" }
  | { phase: "failed"; problem: CodexProblem };

export type PanelView =
  | "loading"
  | "unavailable"
  | "idle"
  | "starting"
  | "awaiting_approval"
  /** A session is running that this page did not start (or after a reload); its link and code are gone. */
  | "orphaned"
  | "success"
  | "failure";

export const isSigningIn = (server: CodexStatus | null) =>
  server !== null && (server.state === "starting" || server.state === "awaiting_approval");

export function panelView(server: CodexStatus | null, local: Local): PanelView {
  switch (local.phase) {
    case "starting":
      return "starting";
    case "link":
      return "awaiting_approval";
    case "done":
      return "success";
    case "failed":
      return "failure";
    case "form":
      break;
  }
  if (!server) return "loading";
  if (!server.available) return "unavailable";
  return isSigningIn(server) ? "orphaned" : "idle";
}

/**
 * How the open sign-in ended on the server, else null while it is still running.
 * `askedAt` is when the poll behind `server` began. A poll begun before `since` may predate the session, so it is ignored.
 */
export function linkOutcome(
  server: CodexStatus | null,
  askedAt: number,
  local: Local,
): LinkOutcome | null {
  if (local.phase !== "link" || !server || askedAt < local.since) return null;
  switch (server.state) {
    case "awaiting_approval":
    case "starting":
      return null;
    case "succeeded":
      return { kind: "succeeded" };
    case "failed":
      return { kind: "failed", problem: failureProblem(server.failure ?? "failed") };
    case "idle":
      return {
        kind: "failed",
        problem: { message: "The sign-in session ended. Start again." + KEPT, fallback: false },
      };
  }
}

export interface CodexCardPrompt {
  signingIn: boolean;
  /** True when the card asks for a sign-in. */
  reauth: boolean;
}

export function cardPrompt(
  server: CodexStatus | null,
  providerState: string | undefined,
): CodexCardPrompt {
  return { signingIn: isSigningIn(server), reauth: providerState === "reauth_required" };
}
