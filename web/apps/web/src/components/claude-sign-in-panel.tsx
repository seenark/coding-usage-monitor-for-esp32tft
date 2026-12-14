import { Button, buttonVariants } from "@web/ui/components/button";
import { Input } from "@web/ui/components/input";
import { cn } from "@web/ui/lib/utils";
import { ExternalLink, Loader2, TriangleAlert } from "lucide-react";
import { useEffect, useId, useState } from "react";

import { CopyButton } from "@/components/copy-button";
import { Panel } from "@/components/page";
import { useClaudeSignIn } from "@/hooks/use-claude-sign-in";
import { useStatus } from "@/hooks/use-status";
import { api, ApiError } from "@/lib/api";
import {
  endedLink,
  endsSession,
  errorProblem,
  failureProblem,
  FALLBACK_COMMAND,
  loginEndsLine,
  panelView,
  secondsLeft,
  validateCode,
  validatePassphrase,
  type Local,
  type Problem,
} from "@/lib/claude-sign-in";
import { shortDuration } from "@/lib/format";

const FORM: Local = { phase: "form" };
const DONE_VISIBLE_MS = 8000;

const buttonClass = "h-11 rounded-lg px-4 text-sm md:h-10";
const inputClass = "h-11 rounded-lg text-base md:h-10";

const asApiError = (error: unknown) => (error instanceof ApiError ? error : new ApiError(0, "unreachable"));

/**
 * The passphrase, the code and the link live only in this component's state.
 * They are dropped when the session ends, and never reach a URL, storage, a log or a toast.
 */
export function ClaudeSignInPanel() {
  const { server, askedAt, refetch } = useClaudeSignIn();
  const { now } = useStatus();
  const [local, setLocal] = useState<Local>(FORM);
  const [passphrase, setPassphrase] = useState("");
  const [code, setCode] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const [lockedUntil, setLockedUntil] = useState<number | null>(null);
  const [tick, setTick] = useState(() => Date.now());
  const passphraseId = useId();
  const codeId = useId();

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

  // The server ended the session (expiry, restart, cancel elsewhere): drop the link and secrets.
  const ended = endedLink(server, askedAt, local);
  useEffect(() => {
    if (!ended) return;
    setPassphrase("");
    setCode("");
    setProblem(null);
    setLocal({ phase: "failed", problem: ended });
  }, [ended]);

  function dropSecrets() {
    setPassphrase("");
    setCode("");
  }

  function fail(error: ApiError, next: Local): Problem {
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
      const url = await api.claudeSignIn.start(passphrase);
      setLocal({ phase: "link", url, since: Date.now() });
    } catch (error) {
      const e = asApiError(error);
      if (e.code === "link_timeout" || e.code === "failed") {
        dropSecrets();
        setLocal({ phase: "failed", problem: errorProblem(e.status, e.code) });
      } else {
        setProblem(fail(e, FORM));
      }
    } finally {
      void refetch();
    }
  }

  async function submit(url: string) {
    const checked = validateCode(code);
    if (checked.error !== null) return setProblem({ message: checked.error, fallback: false });
    setProblem(null);
    setLocal({ phase: "verifying" });
    try {
      const result = await api.claudeSignIn.submitCode(passphrase, checked.code);
      dropSecrets();
      setLocal({ phase: "done", loginEndsAt: result.login_ends_at });
    } catch (error) {
      const e = asApiError(error);
      if (endsSession(e.status, e.code)) {
        dropSecrets();
        setLocal({ phase: "failed", problem: errorProblem(e.status, e.code) });
      } else if (e.code === "no_session") {
        dropSecrets();
        setProblem(fail(e, FORM));
      } else {
        // Wrong passphrase, bad input, lockout or no connection: the session is still open.
        setProblem(fail(e, { phase: "link", url, since: Date.now() }));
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
      await api.claudeSignIn.cancel(passphrase);
      dropSecrets();
      setLocal(FORM);
    } catch (error) {
      const e = asApiError(error);
      if (e.code === "no_session") dropSecrets();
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
        name="claude-signin-passphrase"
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
  const endsLine = server ? loginEndsLine(server.login_ends_at, now) : null;
  const renewal = server?.renewal_due ?? false;

  let body;
  switch (view) {
    case "loading":
      body = <p className="text-muted-foreground">Checking sign-in…</p>;
      break;
    case "unavailable":
      body = (
        <>
          <p>
            Signing in from this page needs a Sign-in passphrase. Create one by running setup on the server, then reload this
            page.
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
            Enter the passphrase, open the link it gives you, sign in to Claude, then paste the code back here.
          </p>
          {passphraseField}
          {server?.state === "failed" && server.failure && (
            <p className="text-muted-foreground">Last attempt: {failureProblem(server.failure).message}</p>
          )}
          {lockLine}
          {problemLine}
          <Button type="submit" disabled={locked} className={cn(buttonClass, "self-start")}>
            Start sign-in
          </Button>
        </form>
      );
      break;
    case "starting":
      body = <Busy text="Getting the sign-in link…" />;
      break;
    case "awaiting_code":
      body =
        local.phase === "link" ? (
          <form
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              void submit(local.url);
            }}
          >
            <ol className="flex list-decimal flex-col gap-1 pl-5 marker:text-primary">
              <li>Open the link and sign in to Claude.</li>
              <li>Copy the code Anthropic shows you.</li>
              <li>Paste it below and submit.</li>
            </ol>
            <div className="flex flex-col gap-2">
              <a
                href={local.url}
                target="_blank"
                rel="noopener noreferrer"
                className={cn(buttonVariants({ variant: "default" }), buttonClass, "gap-2 self-start")}
              >
                <ExternalLink aria-hidden /> Open sign-in link
              </a>
              <div className="flex items-center gap-2">
                <code className="min-w-0 flex-1 overflow-x-auto rounded-lg bg-background px-3 py-2.5 font-mono text-xs whitespace-nowrap">
                  {local.url}
                </code>
                <CopyButton text={local.url} label="Copy sign-in link" />
              </div>
            </div>
            <div className="flex flex-col gap-2">
              <label htmlFor={codeId} className="font-medium">
                Code from Anthropic
              </label>
              <Input
                id={codeId}
                name="claude-signin-code"
                value={code}
                onChange={(event) => setCode(event.target.value)}
                autoComplete="off"
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
                className={cn(inputClass, "font-mono")}
              />
            </div>
            {lockLine}
            {problemLine}
            <div className="flex flex-wrap gap-2">
              <Button type="submit" disabled={locked} className={buttonClass}>
                Submit code
              </Button>
              <Button type="button" variant="outline" onClick={() => void cancel()} className={buttonClass}>
                Cancel
              </Button>
            </div>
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
            {server?.state === "verifying" ? "A sign-in is being verified." : "A sign-in is in progress."} Its link is only shown
            once and is not available here. Wait for it to end, or cancel it with the passphrase and start again.
          </p>
          {passphraseField}
          {lockLine}
          {problemLine}
          <Button type="submit" variant="outline" disabled={locked} className={cn(buttonClass, "self-start")}>
            Cancel sign-in
          </Button>
        </form>
      );
      break;
    case "verifying":
      body = <Busy text="Verifying the code…" />;
      break;
    case "success":
      body = (
        <div role="status" className="flex flex-col gap-2">
          <p className="font-medium text-good">Signed in to Claude.</p>
          <p className="text-muted-foreground">
            {local.phase === "done" && loginEndsLine(local.loginEndsAt, now)}
            {" "}Usage appears on the next refresh.
          </p>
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
            {local.problem.fallback && <Fallback />}
            <Button type="button" variant="outline" onClick={() => setLocal(FORM)} className={cn(buttonClass, "self-start")}>
              Back
            </Button>
          </div>
        ) : null;
      break;
  }

  return (
    <Panel aria-labelledby="claude-sign-in" className="flex flex-col gap-4">
      <h2 id="claude-sign-in" className="text-base font-semibold">
        Sign in to Claude
      </h2>
      {renewal && (
        <p role="status" className="flex items-start gap-2 font-medium text-warn">
          <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
          <span>The login ends soon. Sign in again before it does.</span>
        </p>
      )}
      {endsLine && view !== "success" && <p className="text-muted-foreground">{endsLine}</p>}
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
      <p className="text-muted-foreground">Or sign in from a terminal on the machine that runs quota-server:</p>
      <div className="flex items-center gap-2">
        <code className="min-w-0 flex-1 overflow-x-auto rounded-lg bg-background px-3 py-2.5 font-mono text-sm whitespace-nowrap">
          {FALLBACK_COMMAND}
        </code>
        <CopyButton text={FALLBACK_COMMAND} label="Copy sign-in command" />
      </div>
    </div>
  );
}
