/**
 * The sign-in screen.
 *
 * Shown when the server requires a session token this browser does not have.
 * There are two ways to sign in, both proving possession of a trusted key:
 *
 * - a NIP-07 browser extension, which holds the key and signs on request; or
 * - a private key (`nsec`) pasted here, kept in memory for this page load only.
 *
 * The extension is the safer default and is offered first. The private key is
 * the fallback for when no extension is present: it never leaves this tab — not
 * to storage, not to the server — and a reload forgets it. Either way the same
 * key that signs approvals is the key that opens the repository.
 */

import { useCallback, useState } from "react";

import { signIn, type SignInResult } from "@/api/auth";
import { localSignerFromNsec } from "@/api/localSigner";
import { setActiveProvider } from "@/api/provider";
import { Button } from "@/components/ui/button";

/** The one thing this screen does when a login succeeds: reload the session. */
export interface LoginScreenProps {
  /** Called after a successful sign-in, to refetch with the new token. */
  onSignedIn: () => void;
}

/** The message under the controls for each way a sign-in can end short of success. */
function noticeFor(result: Exclude<SignInResult, { kind: "signed-in" }>): string {
  switch (result.kind) {
    case "no-extension":
      return "No Nostr extension is installed. Install a NIP-07 signer, or paste a private key below.";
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
  const [nsec, setNsec] = useState("");

  const finish = useCallback(
    (result: SignInResult) => {
      if (result.kind === "signed-in") {
        onSignedIn();
        return;
      }
      setNotice(noticeFor(result));
      setBusy(false);
    },
    [onSignedIn],
  );

  const withExtension = useCallback(async () => {
    setBusy(true);
    setNotice(null);
    // No active provider set: signIn falls back to the browser extension.
    setActiveProvider(null);
    finish(await signIn());
  }, [finish]);

  const withPrivateKey = useCallback(async () => {
    setBusy(true);
    setNotice(null);
    const signer = localSignerFromNsec(nsec);
    // Drop the typed key from component state immediately; the signer holds the
    // decoded secret in its own closure and nothing else needs the text.
    setNsec("");
    if (signer === null) {
      setNotice("That is not a valid nsec private key.");
      setBusy(false);
      return;
    }
    // Sign with this key from here on, and keep its session in memory only —
    // never persisted, since the key it depends on is not either.
    setActiveProvider(signer.provider);
    const result = await signIn(signer.provider, undefined, undefined, undefined, false);
    if (result.kind !== "signed-in") {
      // A key that could not sign in should not stay the active signer.
      setActiveProvider(null);
    }
    finish(result);
  }, [finish, nsec]);

  return (
    <main className="mx-auto flex min-h-dvh max-w-2xl flex-col justify-center px-sg-gutter py-12">
      <div className="flex flex-col gap-4">
        <div className="flex flex-col gap-2">
          <h1 className="text-base font-semibold text-foreground">Sign in to review</h1>
          <p className="text-sm text-foreground">
            This repository is opened with a trusted key. Sign in to see the surface and sign
            declarations.
          </p>
        </div>

        <Button
          type="button"
          size="sm"
          className="self-start"
          disabled={busy}
          data-testid="sign-in"
          onClick={() => {
            void withExtension();
          }}
        >
          {busy ? "Signing in…" : "Sign in with your Nostr extension"}
        </Button>

        <form
          className="flex flex-col gap-2 border-t border-border pt-4"
          onSubmit={(event) => {
            event.preventDefault();
            void withPrivateKey();
          }}
        >
          <label htmlFor="sg-nsec" className="text-sm text-foreground">
            Or paste a private key
          </label>
          <div className="flex gap-2">
            <input
              id="sg-nsec"
              type="password"
              autoComplete="off"
              spellCheck={false}
              placeholder="nsec1…"
              value={nsec}
              disabled={busy}
              data-testid="nsec-input"
              className="flex-1 rounded-md border border-border bg-background px-3 py-1.5 font-mono text-sm text-foreground placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              onChange={(event) => {
                setNsec(event.target.value);
              }}
            />
            <Button
              type="submit"
              size="sm"
              variant="outline"
              disabled={busy || nsec.trim() === ""}
              data-testid="nsec-sign-in"
            >
              Sign in
            </Button>
          </div>
          <p className="text-xs text-muted-foreground">
            Kept in this tab, in memory only. It is never stored and never sent — only the
            signatures it makes are, exactly as with an extension. A reload forgets it.
          </p>
        </form>

        {notice === null ? null : (
          <p className="text-sm text-muted-foreground" data-testid="sign-in-notice" role="status">
            {notice}
          </p>
        )}
      </div>
    </main>
  );
}
