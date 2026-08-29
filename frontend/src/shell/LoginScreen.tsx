/**
 * The sign-in screen.
 *
 * Shown when the server requires a session token this browser does not have.
 * The reviewer signs a NIP-98 event with their Nostr extension; the server
 * accepts it only if the key is one of the repository's trusted keys. The same
 * key that signs approvals is the key that opens the repository, so there is no
 * password and nothing to store but the token the login returns.
 */

import { useCallback, useState } from "react";

import { signIn, type SignInResult } from "@/api/auth";
import { Button } from "@/components/ui/button";

/** The one thing this screen does when a login succeeds: reload the session. */
export interface LoginScreenProps {
  /** Called after a successful sign-in, to refetch with the new token. */
  onSignedIn: () => void;
}

/** The message under the button for each way a sign-in can end short of success. */
function noticeFor(result: Exclude<SignInResult, { kind: "signed-in" }>): string {
  switch (result.kind) {
    case "no-extension":
      return "No Nostr extension is installed. Install a NIP-07 signer, then sign in.";
    case "refused":
      return "The extension did not return a signature.";
    case "untrusted":
      return "That key signed correctly, but it is not one of this repository's trusted keys.";
    case "error":
      return result.message;
  }
}

export function LoginScreen({ onSignedIn }: LoginScreenProps) {
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  const attempt = useCallback(async () => {
    setBusy(true);
    setNotice(null);
    const result = await signIn();
    if (result.kind === "signed-in") {
      onSignedIn();
      return;
    }
    setNotice(noticeFor(result));
    setBusy(false);
  }, [onSignedIn]);

  return (
    <main className="mx-auto flex min-h-dvh max-w-2xl flex-col justify-center px-sg-gutter py-12">
      <div className="flex flex-col gap-3">
        <h1 className="text-base font-semibold text-foreground">Sign in to review</h1>
        <p className="text-sm text-foreground">
          This repository is opened with a trusted key. Sign in with your Nostr extension to see
          the surface and sign declarations.
        </p>
        <Button
          type="button"
          size="sm"
          className="self-start"
          disabled={busy}
          data-testid="sign-in"
          onClick={() => {
            void attempt();
          }}
        >
          {busy ? "Signing in…" : "Sign in with your Nostr extension"}
        </Button>
        {notice === null ? null : (
          <p className="text-sm text-muted-foreground" data-testid="sign-in-notice" role="status">
            {notice}
          </p>
        )}
      </div>
    </main>
  );
}
