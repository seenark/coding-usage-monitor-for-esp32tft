// Claude sign-in from the Admin app: response parsing, input rules and wording.
// Pure on purpose. Nothing here stores or logs a passphrase, code or link.

export const SIGN_IN_STATES = ["idle", "starting", "awaiting_code", "verifying", "succeeded", "failed"] as const;
export type SignInState = (typeof SIGN_IN_STATES)[number];

export const FAILURES = [
  "link_timeout",
  "code_rejected",
  "not_subscription",
  "missing_scope",
  "expired",
  "failed",
] as const;
export type Failure = (typeof FAILURES)[number];

export interface SignInStatus {
  available: boolean;
  state: SignInState;
  failure: Failure | null;
  /** RFC 3339 UTC, or null when unknown. */
  login_ends_at: string | null;
  renewal_due: boolean;
}

export interface CodeResult {
  login_ends_at: string | null;
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const isDate = (value: unknown): value is string => typeof value === "string" && !Number.isNaN(Date.parse(value));

/** Returns null when the body does not match the contract. */
export function parseSignInStatus(json: unknown): SignInStatus | null {
  if (!isObject(json)) return null;
  const { available, state, failure, login_ends_at, renewal_due } = json;
  if (typeof available !== "boolean" || typeof renewal_due !== "boolean") return null;
  if (!SIGN_IN_STATES.includes(state as SignInState)) return null;
  if (failure !== null && !FAILURES.includes(failure as Failure)) return null;
  if (login_ends_at !== null && !isDate(login_ends_at)) return null;
  return {
    available,
    state: state as SignInState,
    failure: failure as Failure | null,
    login_ends_at: login_ends_at as string | null,
    renewal_due,
  };
}

/** The authorize link. Only the claude.ai https origin is ever shown or opened. */
export function parseStartResponse(json: unknown): string | null {
  if (!isObject(json) || typeof json.url !== "string") return null;
  try {
    const url = new URL(json.url);
    return url.protocol === "https:" ? json.url : null;
  } catch {
    return null;
  }
}

export function parseCodeResponse(json: unknown): CodeResult | null {
  if (!isObject(json) || json.state !== "succeeded") return null;
  const ends = json.login_ends_at ?? null;
  if (ends !== null && !isDate(ends)) return null;
  return { login_ends_at: ends };
}

export function parseCancelResponse(json: unknown): boolean {
  return isObject(json) && json.state === "idle";
}

// ---- input rules (the server stays the authority) ----

export const CODE_MAX_LENGTH = 512;

export function validatePassphrase(passphrase: string): string | null {
  return passphrase.length === 0 ? "Enter the Sign-in passphrase." : null;
}

// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/;

/** Trimmed code, or an error message. Surrounding whitespace from copy and paste is dropped. */
export function validateCode(raw: string): { code: string; error: null } | { code: null; error: string } {
  const code = raw.trim();
  if (code.length === 0) return { code: null, error: "Paste the code Anthropic showed you." };
  if (code.length > CODE_MAX_LENGTH) return { code: null, error: "That code is too long. Copy only the code." };
  if (CONTROL.test(code)) return { code: null, error: "That code has characters that cannot be part of it." };
  return { code, error: null };
}

// ---- wording ----

export const FALLBACK_COMMAND = "./scripts/auth.sh claude login";

export interface Problem {
  message: string;
  /** Show the terminal command as the way out. */
  fallback: boolean;
}

const FAILURE_TEXT: Record<Failure, Problem> = {
  link_timeout: { message: "The server did not get a sign-in link in time.", fallback: true },
  code_rejected: { message: "Anthropic did not accept that code. Start again to get a new link.", fallback: false },
  not_subscription: {
    message: "That account has no Claude subscription. Sign in with a Pro or Max account.",
    fallback: false,
  },
  missing_scope: { message: "The sign-in did not grant what usage readings need. Start again.", fallback: false },
  expired: { message: "The sign-in took too long and was closed. Start again.", fallback: false },
  failed: { message: "The sign-in could not finish.", fallback: true },
};

export const failureProblem = (failure: Failure): Problem => FAILURE_TEXT[failure];

/** Wording for an error answer of start, code or cancel. */
export function errorProblem(status: number, code: string): Problem {
  if (status === 0) return { message: "Cannot reach the server.", fallback: false };
  switch (code) {
    case "bad_passphrase":
      return { message: "Wrong passphrase.", fallback: false };
    case "unavailable":
      return { message: "No Sign-in passphrase is set up on the server.", fallback: false };
    case "busy":
      return { message: "A sign-in is already in progress. Cancel it, then start again.", fallback: false };
    case "no_session":
      return { message: "No sign-in is waiting for a code. Start again.", fallback: false };
    case "invalid":
    case "invalid_json":
      return { message: "The server did not accept that input. Check it and try again.", fallback: false };
    case "rate_limited":
      return { message: "Too many wrong passphrases.", fallback: false };
    case "code_rejected":
    case "not_subscription":
    case "missing_scope":
    case "link_timeout":
    case "failed":
      return FAILURE_TEXT[code];
    default:
      return { message: "The server could not do that.", fallback: true };
  }
}

/** True when the code step failed in a way that closes the session on the server. */
export const endsSession = (status: number, code: string) =>
  status === 422 || code === "failed" || code === "expired";

// ---- panel view ----

/** What the panel itself is doing, kept in component state. */
export type Local =
  | { phase: "form" }
  | { phase: "starting" }
  | { phase: "link"; url: string; /** ms since epoch when the session was last known open; only polls begun after this count. */ since: number }
  | { phase: "verifying" }
  | { phase: "done"; loginEndsAt: string | null }
  | { phase: "failed"; problem: Problem };

export type PanelView =
  | "loading"
  | "unavailable"
  | "idle"
  | "starting"
  | "awaiting_code"
  /** A session is running that this page did not start (or after a reload); its link is gone. */
  | "orphaned"
  | "verifying"
  | "success"
  | "failure";

export function panelView(server: SignInStatus | null, local: Local): PanelView {
  switch (local.phase) {
    case "starting":
      return "starting";
    case "link":
      return "awaiting_code";
    case "verifying":
      return "verifying";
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
 * The problem to show when the open link is dead on the server, else null.
 * `askedAt` is when the poll behind `server` began. A poll begun before `since` may predate the session, so it is ignored.
 */
export function endedLink(server: SignInStatus | null, askedAt: number, local: Local): Problem | null {
  if (local.phase !== "link" || !server || askedAt < local.since) return null;
  if (server.state === "awaiting_code") return null;
  if (server.state === "failed") return failureProblem(server.failure ?? "failed");
  return { message: "The sign-in session ended. Start again.", fallback: false };
}

export const isSigningIn = (server: SignInStatus | null) =>
  server !== null && (server.state === "starting" || server.state === "awaiting_code" || server.state === "verifying");

export interface ClaudeCardPrompt {
  signingIn: boolean;
  /** Why the card asks for a sign-in, or null when it does not. */
  prompt: "reauth" | "renewal" | null;
}

export function cardPrompt(server: SignInStatus | null, providerState: string | undefined): ClaudeCardPrompt {
  const signingIn = isSigningIn(server);
  if (providerState === "reauth_required") return { signingIn, prompt: "reauth" };
  if (server?.renewal_due) return { signingIn, prompt: "renewal" };
  return { signingIn, prompt: null };
}

/** Seconds left until `until` (ms since epoch), never negative. */
export const secondsLeft = (until: number, nowMs: number) => Math.max(0, Math.ceil((until - nowMs) / 1000));

export function loginEndsLine(loginEndsAt: string | null, now: number): string | null {
  if (loginEndsAt === null) return null;
  return `Login valid until ${formatEnd(loginEndsAt, now)}.`;
}

function formatEnd(iso: string, now: number): string {
  const days = Math.floor((Date.parse(iso) / 1000 - now) / 86400);
  const date = new Date(iso).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
  if (days < 0) return `${date} (ended)`;
  return days === 0 ? `${date} (today)` : `${date} (in ${days} ${days === 1 ? "day" : "days"})`;
}
