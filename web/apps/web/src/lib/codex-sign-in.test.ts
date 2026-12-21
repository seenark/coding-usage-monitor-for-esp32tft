import { afterEach, describe, expect, test, vi } from "vite-plus/test";

import { api, ApiError } from "./api";
import {
  cardPrompt,
  errorProblem,
  failureProblem,
  linkOutcome,
  panelView,
  parseCodexCancel,
  parseCodexStatus,
  parseDeviceCode,
  startEnded,
  validatePassphrase,
  type CodexStatus,
  type Local,
} from "./codex-sign-in";

const status = (patch: Partial<CodexStatus> = {}): CodexStatus => ({
  available: true,
  state: "idle",
  failure: null,
  ...patch,
});
const FORM: Local = { phase: "form" };
const link = (since = 1000): Local => ({
  phase: "link",
  url: "https://auth.openai.com/codex/device",
  code: "ABCD-1234",
  since,
});

describe("response parsing", () => {
  test("accepts the contract shape", () => {
    const body = { available: true, state: "failed", failure: "not_enabled" };
    expect(parseCodexStatus(body)).toEqual(body);
  });

  test("rejects unknown states and failures", () => {
    const ok = { available: true, state: "idle", failure: null };
    expect(parseCodexStatus({ ...ok, state: "awaiting_code" })).toBeNull();
    expect(parseCodexStatus({ ...ok, failure: "code_rejected" })).toBeNull();
    expect(parseCodexStatus({ ...ok, available: "yes" })).toBeNull();
    expect(parseCodexStatus(null)).toBeNull();
  });

  test("start answer needs an https link and a code", () => {
    expect(
      parseDeviceCode({ url: "https://auth.openai.com/codex/device", code: "ABCD-1234" }),
    ).toEqual({
      url: "https://auth.openai.com/codex/device",
      code: "ABCD-1234",
    });
    expect(parseDeviceCode({ url: "http://auth.openai.com/x", code: "A" })).toBeNull();
    expect(parseDeviceCode({ url: "javascript:alert(1)", code: "A" })).toBeNull();
    expect(parseDeviceCode({ url: "https://auth.openai.com/x", code: " " })).toBeNull();
    expect(parseDeviceCode({ url: "https://auth.openai.com/x" })).toBeNull();
  });

  test("cancel answer reports how the session really ended", () => {
    expect(parseCodexCancel({ state: "idle" })).toEqual({ kind: "idle" });
    expect(parseCodexCancel({ state: "succeeded" })).toEqual({ kind: "succeeded" });
    expect(parseCodexCancel({ state: "failed", failure: "failed" })).toEqual({
      kind: "failed",
      problem: failureProblem("failed"),
    });
    expect(parseCodexCancel({ state: "failed", failure: "bogus" })).toEqual({
      kind: "failed",
      problem: failureProblem("failed"),
    });
    expect(parseCodexCancel({ state: "awaiting_approval" })).toBeNull();
    expect(parseCodexCancel(null)).toBeNull();
  });
});

describe("passphrase", () => {
  test("must not be empty", () => {
    expect(validatePassphrase("")).not.toBeNull();
    expect(validatePassphrase("x")).toBeNull();
  });
});

describe("panel view", () => {
  test("loading, unavailable, idle", () => {
    expect(panelView(null, FORM)).toBe("loading");
    expect(panelView(status({ available: false }), FORM)).toBe("unavailable");
    expect(panelView(status(), FORM)).toBe("idle");
    expect(panelView(status({ state: "failed", failure: "expired" }), FORM)).toBe("idle");
  });

  test("a session this page did not start is orphaned", () => {
    expect(panelView(status({ state: "awaiting_approval" }), FORM)).toBe("orphaned");
    expect(panelView(status({ state: "starting" }), FORM)).toBe("orphaned");
  });

  test("local phases win over the server answer", () => {
    expect(panelView(null, { phase: "starting" })).toBe("starting");
    expect(panelView(status({ state: "awaiting_approval" }), link())).toBe("awaiting_approval");
    expect(panelView(status(), { phase: "done" })).toBe("success");
    expect(panelView(status(), { phase: "failed", problem: failureProblem("failed") })).toBe(
      "failure",
    );
  });
});

describe("how an open sign-in ends", () => {
  test("still running gives nothing", () => {
    expect(linkOutcome(status({ state: "awaiting_approval" }), 2000, link())).toBeNull();
    expect(linkOutcome(status({ state: "starting" }), 2000, link())).toBeNull();
  });

  test("a poll begun before the session opened is ignored", () => {
    expect(linkOutcome(status({ state: "idle" }), 999, link(1000))).toBeNull();
    expect(linkOutcome(status({ state: "succeeded" }), 999, link(1000))).toBeNull();
  });

  test("only an open link can end", () => {
    expect(linkOutcome(status({ state: "succeeded" }), 2000, FORM)).toBeNull();
    expect(linkOutcome(null, 2000, link())).toBeNull();
  });

  test("success", () => {
    expect(linkOutcome(status({ state: "succeeded" }), 2000, link())).toEqual({
      kind: "succeeded",
    });
  });

  test("each failure gets its own wording", () => {
    for (const failure of ["not_enabled", "expired", "failed"] as const) {
      expect(linkOutcome(status({ state: "failed", failure }), 2000, link())).toEqual({
        kind: "failed",
        problem: failureProblem(failure),
      });
    }
    const unknown = linkOutcome(status({ state: "failed" }), 2000, link());
    expect(unknown).toEqual({ kind: "failed", problem: failureProblem("failed") });
  });

  test("idle after an open link means the session ended elsewhere", () => {
    const ended = linkOutcome(status(), 2000, link());
    expect(ended?.kind).toBe("failed");
    expect(ended?.kind === "failed" && ended.problem.message).toMatch(
      /earlier Codex login still works/,
    );
  });
});

describe("wording", () => {
  test("not_enabled says where to enable device-code login and links the help", () => {
    const problem = failureProblem("not_enabled");
    expect(problem.message).toMatch(/Settings > Security/);
    expect(problem.message).toMatch(/workspace admin/);
    expect(problem.help?.href).toBe("https://developers.openai.com/codex/auth");
    expect(problem.fallback).toBe(false);
  });

  test("expired names the 15 minutes", () => {
    expect(failureProblem("expired").message).toMatch(/15 minutes/);
    expect(failureProblem("expired").fallback).toBe(false);
  });

  test("the generic failure offers the terminal command", () => {
    expect(failureProblem("failed").fallback).toBe(true);
    expect(errorProblem(502, "failed").fallback).toBe(true);
    expect(errorProblem(500, "weird").fallback).toBe(true);
  });

  test("only refused or expired sign-ins say the earlier login still works", () => {
    const kept = [
      failureProblem("not_enabled"),
      failureProblem("expired"),
      errorProblem(422, "not_enabled"),
      errorProblem(500, "weird"),
    ];
    for (const { message } of kept) expect(message).toMatch(/earlier Codex login still works/);
    for (const problem of [failureProblem("failed"), errorProblem(502, "failed")]) {
      expect(problem.message).not.toMatch(/still works/);
      expect(problem.message).toMatch(/Sign in again/);
      expect(problem.message).toMatch(/terminal command/);
    }
  });

  test("error answers map to plain messages", () => {
    expect(errorProblem(0, "unreachable").message).toMatch(/Cannot reach/);
    expect(errorProblem(401, "bad_passphrase").message).toMatch(/Wrong passphrase/);
    expect(errorProblem(404, "unavailable").message).toMatch(/passphrase is set up/);
    expect(errorProblem(409, "busy").message).toMatch(/already in progress/);
    expect(errorProblem(409, "no_session").message).toMatch(/Start again/);
    expect(errorProblem(429, "rate_limited").message).toMatch(/Too many/);
    expect(errorProblem(400, "invalid_body").fallback).toBe(false);
  });

  test("start errors that leave no session open", () => {
    expect(startEnded("not_enabled")).toBe(true);
    expect(startEnded("failed")).toBe(true);
    expect(startEnded("busy")).toBe(false);
    expect(startEnded("bad_passphrase")).toBe(false);
  });
});

describe("card prompt", () => {
  test("signing in while starting or awaiting approval", () => {
    expect(cardPrompt(status({ state: "starting" }), "ok").signingIn).toBe(true);
    expect(cardPrompt(status({ state: "awaiting_approval" }), "ok").signingIn).toBe(true);
    expect(cardPrompt(status({ state: "succeeded" }), "ok").signingIn).toBe(false);
    expect(cardPrompt(null, "ok").signingIn).toBe(false);
  });

  test("asks for sign-in only when the provider needs it", () => {
    expect(cardPrompt(status(), "reauth_required")).toEqual({ signingIn: false, reauth: true });
    expect(cardPrompt(status(), "ok").reauth).toBe(false);
    expect(cardPrompt(null, undefined).reauth).toBe(false);
  });
});

describe("api client", () => {
  afterEach(() => vi.unstubAllGlobals());

  const answer = (status: number, body: unknown, headers: Record<string, string> = {}) =>
    new Response(JSON.stringify(body), {
      status,
      headers: { "Content-Type": "application/json", ...headers },
    });

  test("start posts the passphrase in the body and returns link and code", async () => {
    const fetchMock = vi.fn(async () =>
      answer(200, { url: "https://auth.openai.com/codex/device", code: "ABCD-1234" }),
    );
    vi.stubGlobal("fetch", fetchMock);
    await expect(api.codexSignIn.start("secret")).resolves.toEqual({
      url: "https://auth.openai.com/codex/device",
      code: "ABCD-1234",
    });
    const [path, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(path).toBe("/api/codex-sign-in/start");
    expect(path).not.toMatch(/secret/);
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual({ passphrase: "secret" });
  });

  test("a malformed start answer is an error", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => answer(200, { url: "http://x", code: "A" })),
    );
    await expect(api.codexSignIn.start("p")).rejects.toMatchObject({ code: "invalid_response" });
  });

  test("not_enabled and lockout carry their codes", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => answer(422, { error: "not_enabled" })),
    );
    await expect(api.codexSignIn.start("p")).rejects.toMatchObject({
      status: 422,
      code: "not_enabled",
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        answer(429, { error: "rate_limited", retry_after_seconds: 90 }, { "Retry-After": "90" }),
      ),
    );
    const error = await api.codexSignIn.cancel("p").catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).retryAfterSeconds).toBe(90);
  });

  test("status and cancel parse the contract answers", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        answer(200, { available: true, state: "awaiting_approval", failure: null }),
      ),
    );
    await expect(api.codexSignIn.status()).resolves.toEqual({
      available: true,
      state: "awaiting_approval",
      failure: null,
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => answer(200, { state: "idle" })),
    );
    await expect(api.codexSignIn.cancel("p")).resolves.toEqual({ kind: "idle" });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => answer(200, { state: "succeeded" })),
    );
    await expect(api.codexSignIn.cancel("p")).resolves.toEqual({ kind: "succeeded" });
  });
});
