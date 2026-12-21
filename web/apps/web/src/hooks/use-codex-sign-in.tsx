import { createContext, useCallback, useContext, useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";

import { api } from "@/lib/api";
import type { CodexStatus } from "@/lib/codex-sign-in";

// Same cadence as /api/status. Carries no secret, so it is safe to poll.
const POLL_MS = 10_000;

interface SignInContext {
  /** Last good answer, or null before the first one or when the server never answered. */
  server: CodexStatus | null;
  /** When the poll that produced `server` began (ms since epoch). */
  askedAt: number;
  refetch: () => Promise<void>;
}

const Context = createContext<SignInContext | null>(null);

export function CodexSignInProvider({ children }: { children: ReactNode }) {
  const [answer, setAnswer] = useState<{ server: CodexStatus | null; askedAt: number }>({
    server: null,
    askedAt: 0,
  });

  const refetch = useCallback(async () => {
    const askedAt = Date.now();
    try {
      const server = await api.codexSignIn.status();
      setAnswer((previous) => (askedAt >= previous.askedAt ? { server, askedAt } : previous));
    } catch {
      // Keep the last answer; the status poll already reports an unreachable server.
    }
  }, []);

  useEffect(() => {
    let poll: number | undefined;
    const start = () => {
      void refetch();
      poll = window.setInterval(() => void refetch(), POLL_MS);
    };
    const onVisibility = () => {
      clearInterval(poll);
      if (!document.hidden) start();
    };
    if (!document.hidden) start();
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      clearInterval(poll);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [refetch]);

  const value = useMemo(
    () => ({ server: answer.server, askedAt: answer.askedAt, refetch }),
    [answer, refetch],
  );
  return <Context.Provider value={value}>{children}</Context.Provider>;
}

export function useCodexSignIn(): SignInContext {
  const value = useContext(Context);
  if (!value) throw new Error("useCodexSignIn outside CodexSignInProvider");
  return value;
}
