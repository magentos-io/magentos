import { type FormEvent, type ReactNode, useEffect, useState } from "react";
import { describeError } from "@/api/client";
import { setToken } from "@/api/session";
import { listProviders, startSignIn } from "@/api/sign-in";
import { Logo } from "@/components/Logo";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { IdentityProviderSummary } from "@/gen/IdentityProviderSummary";

/** Signs in through the deployment's identity providers. Until it has one,
 * asks for the token the console calls the API with instead, and checks it
 * with `GET /v1/me` before keeping it. */
export function LoginPage({ reason }: { reason?: string }) {
  const [providers, setProviders] = useState<IdentityProviderSummary[] | null>(null);
  const [token, setDraft] = useState("");
  const [error, setError] = useState<string | null>(reason ?? null);
  const [checking, setChecking] = useState(false);

  useEffect(() => {
    let current = true;
    void listProviders().then((found) => {
      if (current) setProviders(found);
    });
    return () => {
      current = false;
    };
  }, []);

  if (providers === null) {
    return <Frame>{null}</Frame>;
  }
  if (providers.length > 0) {
    return (
      <Frame>
        <p className="m-0 text-xs leading-[19px] text-muted-foreground">
          Sign in with your organization's account.
        </p>
        {providers.map((provider) => (
          <Button
            key={provider.id}
            type="button"
            variant="primary"
            size="lg"
            disabled={checking}
            onClick={() => {
              setChecking(true);
              void startSignIn(provider).catch((failure: unknown) => {
                setChecking(false);
                setError(describeError(failure));
              });
            }}
          >
            Continue with {provider.name}
          </Button>
        ))}
        {error && (
          <p role="alert" className="m-0 text-xs text-destructive">
            {error}
          </p>
        )}
      </Frame>
    );
  }

  const submit = async () => {
    const value = token.trim();
    if (!value) return;
    setChecking(true);
    setError(null);
    try {
      // Checked with this token alone, before it is stored.
      const response = await fetch("/v1/me", {
        headers: { Authorization: `Bearer ${value}`, Accept: "application/json" },
        credentials: "omit",
      });
      if (!response.ok) {
        setError(
          response.status === 401
            ? "The API does not accept this token: it is unknown, revoked, or expired."
            : `The API answered ${response.status}.`,
        );
        return;
      }
      setToken(value);
    } catch (failure) {
      setError(describeError(failure));
    } finally {
      setChecking(false);
    }
  };

  return (
    <Frame
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <p className="m-0 text-xs leading-[19px] text-muted-foreground">
        Paste the operator token (<span className="font-mono">MAGENTOS_OPERATOR_TOKEN</span>). An
        agent token works too, with the reads its project allows. The token stays in this tab only.
      </p>
      <label className="flex flex-col gap-1.5 text-xs text-soft">
        Token
        <Input
          type="password"
          autoComplete="off"
          autoFocus
          value={token}
          onChange={(event) => setDraft(event.target.value)}
          className="h-9 font-mono"
          aria-invalid={error !== null}
        />
      </label>
      {error && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {error}
        </p>
      )}
      <Button type="submit" variant="primary" size="lg" disabled={checking || !token.trim()}>
        {checking ? "Checking…" : "Sign in"}
      </Button>
    </Frame>
  );
}

/** The sign-in card. */
function Frame({
  children,
  onSubmit,
}: {
  children: ReactNode;
  onSubmit?: (event: FormEvent<HTMLFormElement>) => void;
}) {
  return (
    <main className="flex min-h-screen items-center justify-center bg-background px-4">
      <form
        className="flex w-full max-w-[380px] flex-col gap-3.5 rounded-xl border border-border-strong bg-popover p-6"
        onSubmit={onSubmit ?? ((event) => event.preventDefault())}
      >
        <div className="flex items-center gap-2.5">
          <Logo size={24} />
          <h1 className="m-0 text-base font-semibold">Magentos console</h1>
        </div>
        {children}
      </form>
    </main>
  );
}
