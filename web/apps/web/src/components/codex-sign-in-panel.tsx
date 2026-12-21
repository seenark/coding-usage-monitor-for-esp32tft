import { Button } from "@web/ui/components/button";
import { Input } from "@web/ui/components/input";
import { cn } from "@web/ui/lib/utils";
import { ExternalLink, Loader2, TriangleAlert } from "lucide-react";
import { useEffect, useId, useState } from "react";

import { CopyButton } from "@/components/copy-button";
import { Panel } from "@/components/page";
import { useCodexSignIn } from "@/hooks/use-codex-sign-in";
import { api, ApiError } from "@/lib/api";
import { secondsLeft } from "@/lib/claude-sign-in";
import {
  errorProblem,
  FALLBACK_COMMAND,
  linkOutcome,
  panelView,
  startEnded,
  validatePassphrase,
  type CodexProblem,
  type Local,
} from "@/lib/codex-sign-in";
import { shortDuration } from "@/lib/format";

const FORM: Local = { phase: "form" };
const DONE_VISIBLE_MS = 8000;

const buttonClass = "h-11 rounded-lg px-4 text-sm md:h-10";
const inputClass = "h-11 rounded-lg text-base md:h-10";

const asApiError = (error: unknown) =>
  error instanceof ApiError ? error : new ApiError(0, "unreachable");

/**
 * The passphrase, the code and the link live only in this component's state.
 * They are dropped when the session ends, and never reach a URL, storage, a log or a toast.
 */
export function CodexSignInPanel({ needsLogin }: { needsLogin: boolean }) {
  const { server, askedAt, refetch } = useCodexSignIn();
  const [local, setLocal] = useState<Local>(FORM);
  const [passphrase, setPassphrase] = useState("");
  const [problem, setProblem] = useState<CodexProblem | null>(null);
  const [lockedUntil, setLockedUntil] = useState<number | null>(null);
  const [tick, setTick] = useState(() => Date.now());
  const passphraseId = useId();

  const view = panelView(server, local);
  const locked = lockedUntil !== null && lockedUntil > tick;
  const lockSeconds = lockedUntil === null ? 0 : secondsLeft(lockedUntil, tick);

  useEffect(() => {
    if (lockedUntil === null) return;
    const timer = window.setInterval(() => {
      const current = Date.now();
      setTick(current);
      if (current >= lockedUntil) setLockedUntil(null);
    }, 1000);
    return () => clearInterval(timer);
  }, [lockedUntil]);

  // After a success, show the result for a while, then return to idle.
  useEffect(() => {
    if (local.phase !== "done") return;
    const timer = window.setTimeout(() => setLocal(FORM), DONE_VISIBLE_MS);
    return () => clearTimeout(timer);
  }, [local.phase]);

  // The poll learned how the session ended: drop the link, code and passphrase.
  const outcome = linkOutcome(server, askedAt, local);
  useEffect(() => {
    if (!outcome) return;
    setPassphrase("");
    setProblem(null);
    setLocal(
      outcome.kind === "succeeded"
        ? { phase: "done" }
        : { phase: "failed", problem: outcome.problem },
    );
  }, [outcome]);

  function fail(error: ApiError, next: Local): CodexProblem {
    const found = errorProblem(error.status, error.code);
    if (error.status === 429) {
      const wait = error.retryAfterSeconds ?? 60;
      setTick(Date.now());
      setLockedUntil(Date.now() + wait * 1000);
    }
    setLocal(next);
    return found;
  }

  async function start() {
    const invalid = validatePassphrase(passphrase);
    if (invalid) return setProblem({ message: invalid, fallback: false });
    setProblem(null);
    setLocal({ phase: "starting" });
    try {
      const device = await api.codexSignIn.start(passphrase);
      setLocal({ phase: "link", url: device.url, code: device.code, since: Date.now() });
    } catch (error) {
      const e = asApiError(error);
      if (startEnded(e.code)) {
        setPassphrase("");
        setLocal({ phase: "failed", problem: errorProblem(e.status, e.code) });
      } else {
        setProblem(fail(e, FORM));
      }
    } finally {
      void refetch();
    }
  }

  async function cancel() {
    const invalid = validatePassphrase(passphrase);
    if (invalid) return setProblem({ message: invalid, fallback: false });
    setProblem(null);
    try {
      const outcome = await api.codexSignIn.cancel(passphrase);
      setPassphrase("");
      // The approval may have landed before the cancel: show that, not the idle form.
      setLocal(
        outcome.kind === "idle"
          ? FORM
          : outcome.kind === "succeeded"
            ? { phase: "done" }
            : { phase: "failed", problem: outcome.problem },
      );
    } catch (error) {
      const e = asApiError(error);
      // The session ended before the cancel arrived: keep the link view so the refetch below
      // shows how it ended (it may have been approved), not the idle form.
      if (e.code === "no_session" && local.phase === "link") return;
      if (e.code === "no_session") setPassphrase("");
      setProblem(fail(e, e.code === "no_session" ? FORM : local));
    } finally {
      void refetch();
    }
  }

  const passphraseField = (
    <div className="flex flex-col gap-2">
      <label htmlFor={passphraseId} className="font-medium">
        Sign-in passphrase
      </label>
      <Input
        id={passphraseId}
        type="password"
        name="codex-signin-passphrase"
        value={passphrase}
        onChange={(event) => setPassphrase(event.target.value)}
        autoComplete="off"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        className={inputClass}
      />
    </div>
  );

  const lockLine = locked && (
    <p role="status" className="text-bad">
      Locked. Try again in {shortDuration(lockSeconds)}.
    </p>
  );
  const problemLine = problem && !locked && (
    <p role="alert" className="flex items-start gap-2 text-bad">
      <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
      <span>{problem.message}</span>
    </p>
  );

  let body;
  switch (view) {
    case "loading":
      body = <p className="text-muted-foreground">Checking sign-in…</p>;
      break;
    case "unavailable":
      body = (
        <>
          <p>
            Signing in from this page needs a Sign-in passphrase. Create one by running setup on the
            server, then reload this page.
          </p>
          <Fallback />
        </>
      );
      break;
    case "idle":
      body = (
        <form
          className="flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            void start();
          }}
        >
          <p className="text-muted-foreground">
            Enter the passphrase, open the link it gives you, sign in to your own ChatGPT account,
            then enter the code there.
          </p>
          {passphraseField}
          {server?.state === "failed" && server.failure === "expired" && (
            <p className="text-muted-foreground">Last attempt: nobody approved it in time.</p>
          )}
          {lockLine}
          {problemLine}
          <Button type="submit" disabled={locked} className={cn(buttonClass, "self-start")}>
            Start sign-in
          </Button>
          {needsLogin && <Fallback />}
        </form>
      );
      break;
    case "starting":
      body = <Busy text="Getting the sign-in link and code…" />;
      break;
    case "awaiting_approval":
      body =
        local.phase === "link" ? (
          <form
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              void cancel();
            }}
          >
            <p>
              Open the link, sign in to your own ChatGPT account, enter the code there and wait
              here. This page updates when you approve.
            </p>
            <div className="flex flex-col gap-2">
              <p className="font-medium">Link</p>
              <div className="flex items-center gap-2">
                <a
                  href={local.url}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="flex min-h-11 min-w-0 flex-1 items-center gap-2 overflow-x-auto rounded-lg bg-background px-3 py-2.5 font-mono text-xs whitespace-nowrap underline"
                >
                  <ExternalLink className="size-4 shrink-0" aria-hidden />
                  {local.url}
                </a>
                <CopyButton text={local.url} label="Copy sign-in link" />
              </div>
            </div>
            <div className="flex flex-col gap-2">
              <p className="font-medium">One-time code</p>
              <div className="flex items-center gap-2">
                <code className="min-w-0 flex-1 overflow-x-auto rounded-lg bg-background px-3 py-2.5 font-mono text-base tracking-widest whitespace-nowrap">
                  {local.code}
                </code>
                <CopyButton text={local.code} label="Copy one-time code" />
              </div>
            </div>
            <Busy text="Waiting for approval…" />
            {passphraseField}
            {lockLine}
            {problemLine}
            <Button
              type="submit"
              variant="outline"
              disabled={locked}
              className={cn(buttonClass, "self-start")}
            >
              Cancel sign-in
            </Button>
          </form>
        ) : null;
      break;
    case "orphaned":
      body = (
        <form
          className="flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            void cancel();
          }}
        >
          <p>
            A sign-in is in progress. Its link and code are only shown once and are not available
            here. Wait for it to end, or cancel it with the passphrase and start again.
          </p>
          {passphraseField}
          {lockLine}
          {problemLine}
          <Button
            type="submit"
            variant="outline"
            disabled={locked}
            className={cn(buttonClass, "self-start")}
          >
            Cancel sign-in
          </Button>
        </form>
      );
      break;
    case "success":
      body = (
        <div role="status" className="flex flex-col gap-2">
          <p className="font-medium text-good">Signed in to Codex.</p>
          <p className="text-muted-foreground">Usage appears on the next refresh.</p>
        </div>
      );
      break;
    case "failure":
      body =
        local.phase === "failed" ? (
          <div role="alert" className="flex flex-col gap-3">
            <p className="flex items-start gap-2 text-bad">
              <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
              <span>{local.problem.message}</span>
            </p>
            {local.problem.help && (
              <a
                href={local.problem.help.href}
                target="_blank"
                rel="noopener noreferrer"
                className="inline-flex min-h-11 items-center gap-2 self-start underline"
              >
                <ExternalLink className="size-4" aria-hidden />
                {local.problem.help.label}
              </a>
            )}
            {local.problem.fallback && <Fallback />}
            <Button
              type="button"
              variant="outline"
              onClick={() => setLocal(FORM)}
              className={cn(buttonClass, "self-start")}
            >
              Back
            </Button>
          </div>
        ) : null;
      break;
  }

  return (
    <Panel aria-labelledby="codex-sign-in" className="flex flex-col gap-4">
      <h2 id="codex-sign-in" className="text-base font-semibold">
        Sign in to Codex
      </h2>
      {body}
    </Panel>
  );
}

function Busy({ text }: { text: string }) {
  return (
    <p role="status" className="flex items-center gap-2 text-muted-foreground">
      <Loader2 className="size-4 animate-spin" aria-hidden />
      {text}
    </p>
  );
}

function Fallback() {
  return (
    <div className="flex flex-col gap-2">
      <p className="text-muted-foreground">
        Or sign in from a terminal on the machine that runs quota-server:
      </p>
      <div className="flex items-center gap-2">
        <code className="min-w-0 flex-1 overflow-x-auto rounded-lg bg-background px-3 py-2.5 font-mono text-sm whitespace-nowrap">
          {FALLBACK_COMMAND}
        </code>
        <CopyButton text={FALLBACK_COMMAND} label="Copy sign-in command" />
      </div>
    </div>
  );
}
