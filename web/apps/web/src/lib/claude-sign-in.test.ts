import { afterEach, describe, expect, test, vi } from "vite-plus/test";

import { api, ApiError } from "./api";
import {
  cardPrompt,
  endedLink,
  endsSession,
  errorProblem,
  failureProblem,
  loginEndsLine,
  panelView,
  parseCodeResponse,
  parseSignInStatus,
  parseStartResponse,
  validateCode,
  validatePassphrase,
  type Local,
  type SignInStatus,
} from "./claude-sign-in";

const status = (patch: Partial<SignInStatus> = {}): SignInStatus => ({
  available: true,
  state: "idle",
  failure: null,
  login_ends_at: null,
  renewal_due: false,
  ...patch,
});
const FORM: Local = { phase: "form" };

describe("response parsing", () => {
  test("accepts the contract shape", () => {
    const body = { available: true, state: "failed", failure: "expired", login_ends_at: "2026-11-01T00:00:00Z", renewal_due: true };
    expect(parseSignInStatus(body)).toEqual(body);
  });

  test("rejects unknown states, failures and malformed dates", () => {
    const ok = { available: true, state: "idle", failure: null, login_ends_at: null, renewal_due: false };
    expect(parseSignInStatus({ ...ok, state: "done" })).toBeNull();
    expect(parseSignInStatus({ ...ok, failure: "boom" })).toBeNull();
    expect(parseSignInStatus({ ...ok, login_ends_at: "soon" })).toBeNull();
    expect(parseSignInStatus({ ...ok, renewal_due: "no" })).toBeNull();
    expect(parseSignInStatus(null)).toBeNull();
  });

  test("the link must be https", () => {
    expect(parseStartResponse({ url: "https://claude.ai/oauth/authorize?x=1" })).toBe("https://claude.ai/oauth/authorize?x=1");
    expect(parseStartResponse({ url: "javascript:alert(1)" })).toBeNull();
    expect(parseStartResponse({ url: "http://claude.ai/x" })).toBeNull();
    expect(parseStartResponse({})).toBeNull();
  });

  test("code response needs state succeeded and a valid or null end date", () => {
    expect(parseCodeResponse({ state: "succeeded", login_ends_at: null })).toEqual({ login_ends_at: null });
    expect(parseCodeResponse({ state: "succeeded", login_ends_at: "2026-11-01T00:00:00Z" })).toEqual({
      login_ends_at: "2026-11-01T00:00:00Z",
    });
    expect(parseCodeResponse({ state: "failed" })).toBeNull();
  });
});

describe("input validation", () => {
  test("passphrase must not be empty", () => {
    expect(validatePassphrase("")).not.toBeNull();
    expect(validatePassphrase("x")).toBeNull();
  });

  test("code is trimmed and bounded to 1..=512 with no control characters", () => {
    expect(validateCode("  abc#def \n")).toEqual({ code: "abc#def", error: null });
    expect(validateCode("   ").code).toBeNull();
    expect(validateCode("a".repeat(512)).error).toBeNull();
    expect(validateCode("a".repeat(513)).code).toBeNull();
    expect(validateCode("ab\u0000c").code).toBeNull();
    expect(validateCode("ab\tc").code).toBeNull();
  });
});

describe("state to UI", () => {
  test("view follows the panel's own phase first, then the server", () => {
    expect(panelView(null, FORM)).toBe("loading");
    expect(panelView(status({ available: false }), FORM)).toBe("unavailable");
    expect(panelView(status(), FORM)).toBe("idle");
    expect(panelView(status({ state: "succeeded" }), FORM)).toBe("idle");
    expect(panelView(status({ state: "awaiting_code" }), FORM)).toBe("orphaned");
    expect(panelView(status({ state: "verifying" }), FORM)).toBe("orphaned");
    expect(panelView(status(), { phase: "starting" })).toBe("starting");
    expect(panelView(status({ state: "starting" }), { phase: "link", url: "https://x", since: 0 })).toBe("awaiting_code");
    expect(panelView(status(), { phase: "verifying" })).toBe("verifying");
    expect(panelView(status(), { phase: "done", loginEndsAt: null })).toBe("success");
    expect(panelView(status(), { phase: "failed", problem: failureProblem("failed") })).toBe("failure");
  });

  test("an open link is dropped when a fresh poll shows the session gone", () => {
    const link: Local = { phase: "link", url: "https://x", since: 1000 };
    expect(endedLink(status({ state: "awaiting_code" }), 2000, link)).toBeNull();
    expect(endedLink(status({ state: "failed", failure: "expired" }), 2000, link)).toEqual(failureProblem("expired"));
    expect(endedLink(status({ state: "idle" }), 2000, link)?.message).toMatch(/ended.*Start again/);
    // A poll that began before the link existed may predate the session.
    expect(endedLink(status({ state: "idle" }), 999, link)).toBeNull();
    expect(endedLink(status({ state: "idle" }), 1000, link)).not.toBeNull();
    // Not on a link, or no answer yet: nothing to drop.
    expect(endedLink(status({ state: "idle" }), 2000, { phase: "verifying" })).toBeNull();
    expect(endedLink(null, 2000, link)).toBeNull();
  });

  test("terminal fallback is offered only where the server cannot help", () => {
    expect(failureProblem("link_timeout").fallback).toBe(true);
    expect(failureProblem("failed").fallback).toBe(true);
    expect(failureProblem("code_rejected").fallback).toBe(false);
    expect(errorProblem(502, "link_timeout").fallback).toBe(true);
  });

  test("error wording never echoes the server body", () => {
    expect(errorProblem(401, "bad_passphrase").message).toBe("Wrong passphrase.");
    expect(errorProblem(422, "not_subscription").message).toMatch(/subscription/);
    expect(errorProblem(0, "unreachable").message).toBe("Cannot reach the server.");
    expect(errorProblem(500, "secret-url-here").message).not.toMatch(/secret/);
  });

  test("which code failures close the session", () => {
    expect(endsSession(422, "code_rejected")).toBe(true);
    expect(endsSession(502, "failed")).toBe(true);
    expect(endsSession(401, "bad_passphrase")).toBe(false);
    expect(endsSession(429, "rate_limited")).toBe(false);
    expect(endsSession(400, "invalid")).toBe(false);
  });

  test("Claude card prompts for sign-in and shows a running session", () => {
    expect(cardPrompt(status({ state: "awaiting_code" }), "ok")).toEqual({ signingIn: true, prompt: null });
    expect(cardPrompt(status(), "reauth_required")).toEqual({ signingIn: false, prompt: "reauth" });
    expect(cardPrompt(status({ renewal_due: true }), "ok")).toEqual({ signingIn: false, prompt: "renewal" });
    expect(cardPrompt(null, "ok")).toEqual({ signingIn: false, prompt: null });
  });

  test("login end date line", () => {
    const now = Date.parse("2026-10-01T00:00:00Z") / 1000;
    expect(loginEndsLine(null, now)).toBeNull();
    expect(loginEndsLine("2026-10-04T00:00:00Z", now)).toMatch(/in 3 days/);
    expect(loginEndsLine("2026-09-01T00:00:00Z", now)).toMatch(/ended/);
  });
});

describe("secrets stay out of URLs and errors", () => {
  afterEach(() => vi.unstubAllGlobals());

  test("passphrase and code go only in the JSON body", async () => {
    const fetchMock = vi.fn(async () => Response.json({ url: "https://claude.ai/a" }));
    vi.stubGlobal("fetch", fetchMock);
    await api.claudeSignIn.start("pw-secret");
    const [path, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(path).toBe("/api/claude-sign-in/start");
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual({ passphrase: "pw-secret" });
    expect(JSON.stringify(init.headers)).not.toContain("pw-secret");

    fetchMock.mockImplementationOnce(async () => Response.json({ state: "succeeded", login_ends_at: null }));
    await api.claudeSignIn.submitCode("pw-secret", "code-secret");
    const [codePath, codeInit] = fetchMock.mock.calls[1] as unknown as [string, RequestInit];
    expect(codePath).toBe("/api/claude-sign-in/code");
    expect(JSON.parse(codeInit.body as string)).toEqual({ passphrase: "pw-secret", code: "code-secret" });
  });

  test("an error carries only the code, and a malformed success is an error", async () => {
    vi.stubGlobal("fetch", async () => Response.json({ error: "rate_limited", retry_after_seconds: 42 }, { status: 429 }));
    const error = await api.claudeSignIn.start("pw-secret").catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).retryAfterSeconds).toBe(42);
    expect((error as ApiError).message).toBe("rate_limited");

    vi.stubGlobal("fetch", async () => Response.json({ url: "http://insecure" }));
    await expect(api.claudeSignIn.start("pw-secret")).rejects.toMatchObject({ code: "invalid_response" });
  });
});
