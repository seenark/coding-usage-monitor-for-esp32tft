import { HeadContent, Outlet, createRootRoute } from "@tanstack/react-router";
import { Toaster } from "@web/ui/components/sonner";

import { AppShell } from "@/components/app-shell";
import { ClaudeSignInProvider } from "@/hooks/use-claude-sign-in";
import { CodexSignInProvider } from "@/hooks/use-codex-sign-in";
import { StatusProvider } from "@/hooks/use-status";

import "../index.css";

export const Route = createRootRoute({
  component: RootComponent,
  head: () => ({
    meta: [
      { title: "AI Quota Monitor" },
      { name: "description", content: "Admin app for the AI quota monitor." },
    ],
  }),
});

function RootComponent() {
  return (
    <>
      <HeadContent />
      <StatusProvider>
        <ClaudeSignInProvider>
          <CodexSignInProvider>
            <AppShell>
              <Outlet />
            </AppShell>
          </CodexSignInProvider>
        </ClaudeSignInProvider>
      </StatusProvider>
      <Toaster position="top-center" richColors />
    </>
  );
}
