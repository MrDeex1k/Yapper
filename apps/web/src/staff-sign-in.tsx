import { useState, type FormEvent } from "react";
import { ArrowRight, LogIn } from "lucide-react";
import type { CurrentUser } from "@yapper/api";
import { messages, type Locale } from "@yapper/i18n";
import { Button, Dialog, Input } from "@yapper/ui";
import { login } from "./api";
import { errorText } from "./errors";

export function AccountFields({ locale, setup = false }: { locale: Locale; setup?: boolean }) {
  const t = messages[locale];
  return (
    <>
      <label>
        {t.username}
        <Input
          name="username"
          required
          minLength={3}
          maxLength={32}
          pattern="[a-zA-Z0-9_]+"
          autoComplete="username"
        />
      </label>
      <label>
        {t.password}
        <Input
          name="password"
          type="password"
          required
          autoComplete={setup ? "new-password" : "current-password"}
          aria-describedby={setup ? "password-hint" : undefined}
        />
      </label>
      {setup && (
        <p id="password-hint" className="field-hint">
          {t.passwordHint}
        </p>
      )}
    </>
  );
}

export function StaffSignIn({
  locale,
  onEnter,
  onBack,
}: {
  locale: Locale;
  onEnter: (user: CurrentUser) => void;
  onBack?: () => void;
}) {
  const t = messages[locale];
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const form = new FormData(event.currentTarget);
    setBusy(true);
    setError(null);
    try {
      const user = await login(
        String(form.get("username") ?? ""),
        String(form.get("password") ?? ""),
      );
      onEnter(user);
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  }

  const submitButton = (
    <Button type="submit" disabled={busy}>
      {busy ? t.connecting : t.signIn}
      <ArrowRight size={18} aria-hidden="true" />
    </Button>
  );
  const form = (
    <form className="entry-form" onSubmit={(event) => void submit(event)}>
      <AccountFields locale={locale} />
      {error !== null && (
        <p className="error-message" role="alert">
          {errorText(error, locale)}
        </p>
      )}
      {onBack ? (
        submitButton
      ) : (
        <div className="panel-actions">
          <Dialog.Close render={<Button variant="outline" disabled={busy} />}>
            {t.cancel}
          </Dialog.Close>
          {submitButton}
        </div>
      )}
    </form>
  );

  if (onBack) {
    return (
      <>
        {form}
        <Button variant="ghost" disabled={busy} onClick={onBack}>
          {t.back}
        </Button>
      </>
    );
  }
  return (
    <Dialog.Root
      onOpenChange={(open, details) => {
        if (!open && busy) details.cancel();
        else if (open) setError(null);
      }}
    >
      <Dialog.Trigger
        render={<Button size="icon" variant="ghost" />}
        aria-label={t.staffSignIn}
        title={t.staffSignIn}
      >
        <LogIn size={17} aria-hidden="true" />
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Backdrop className="voice-sheet-backdrop" />
        <Dialog.Popup className="staff-sign-in-dialog">
          <Dialog.Title>{t.staffSignIn}</Dialog.Title>
          <Dialog.Description>{t.staffSignInDescription}</Dialog.Description>
          {form}
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
