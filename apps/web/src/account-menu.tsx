import { useState, type FormEvent } from "react";
import { Menu } from "@base-ui/react/menu";
import { UserCog } from "lucide-react";
import { messages, type Locale } from "@yapper/i18n";
import { Button, Dialog, Input } from "@yapper/ui";
import { APIError, changePassword } from "./api";
import { errorText } from "./errors";

type AccountDialog = "password" | "sessions";

export function AccountMenu({
  locale,
  onSignOut,
  onSignOutEverywhere,
  onError,
}: {
  locale: Locale;
  onSignOut: () => Promise<void>;
  onSignOutEverywhere: () => Promise<void>;
  onError: (error: unknown) => void;
}) {
  const t = messages[locale];
  const [dialog, setDialog] = useState<AccountDialog | null>(null);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);

  function open(next: AccountDialog) {
    setSaved(false);
    setError(null);
    setDialog(next);
  }

  async function run(action: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(errorText(e, locale));
    } finally {
      setBusy(false);
    }
  }

  function savePassword(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const field = (name: string) => String(form.get(name) ?? "");
    const next = field("new-password");
    if (next !== field("repeat-password")) {
      setError(t.passwordMismatch);
      return;
    }
    void run(async () => {
      const length = Array.from(next).length;
      if (length < 12 || length > 128) throw new APIError("invalid_password", 400);
      await changePassword(field("current-password"), next);
      setSaved(true);
    });
  }

  const problem = error !== null && (
    <p className="error-message" role="alert">
      {error}
    </p>
  );
  const cancel = (
    <Dialog.Close render={<Button variant="outline" disabled={busy} />}>{t.cancel}</Dialog.Close>
  );

  return (
    <>
      <Menu.Root>
        <Menu.Trigger
          render={<Button size="icon" variant="ghost" />}
          aria-label={t.account}
          title={t.account}
        >
          <UserCog size={17} aria-hidden="true" />
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Positioner sideOffset={4} align="end" className="catalog-menu-position">
            <Menu.Popup className="catalog-menu">
              <Menu.Item onClick={() => open("password")}>{t.changePassword}</Menu.Item>
              <Menu.Item onClick={() => void onSignOut().catch(onError)}>{t.signOut}</Menu.Item>
              <Menu.Item onClick={() => open("sessions")}>{t.signOutEverywhere}</Menu.Item>
            </Menu.Popup>
          </Menu.Positioner>
        </Menu.Portal>
      </Menu.Root>
      <Dialog.Root
        open={dialog !== null}
        onOpenChange={(next, details) => {
          if (busy) details.cancel();
          else if (!next) setDialog(null);
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="voice-sheet-backdrop" />
          <Dialog.Popup className="staff-sign-in-dialog">
            {dialog === "sessions" ? (
              <>
                <Dialog.Title>{t.signOutEverywhere}</Dialog.Title>
                <Dialog.Description>{t.signOutEverywhereNotice}</Dialog.Description>
                {problem}
                <div className="panel-actions">
                  {cancel}
                  <Button
                    variant="destructive"
                    disabled={busy}
                    onClick={() => void run(onSignOutEverywhere)}
                  >
                    {t.signOutEverywhere}
                  </Button>
                </div>
              </>
            ) : (
              <>
                <Dialog.Title>{t.changePassword}</Dialog.Title>
                <Dialog.Description>{t.changePasswordNotice}</Dialog.Description>
                {saved ? (
                  <>
                    <output>{t.passwordChanged}</output>
                    <div className="panel-actions">
                      <Dialog.Close render={<Button />}>{t.close}</Dialog.Close>
                    </div>
                  </>
                ) : (
                  <form className="entry-form" onSubmit={savePassword}>
                    <label>
                      {t.currentPassword}
                      <Input
                        name="current-password"
                        type="password"
                        required
                        autoComplete="current-password"
                      />
                    </label>
                    <label>
                      {t.newPassword}
                      <Input
                        name="new-password"
                        type="password"
                        required
                        autoComplete="new-password"
                        aria-describedby="new-password-hint"
                      />
                    </label>
                    <p id="new-password-hint" className="field-hint">
                      {t.moderatorPasswordHint}
                    </p>
                    <label>
                      {t.repeatPassword}
                      <Input
                        name="repeat-password"
                        type="password"
                        required
                        autoComplete="new-password"
                      />
                    </label>
                    {problem}
                    <div className="panel-actions">
                      {cancel}
                      <Button type="submit" disabled={busy}>
                        {t.changePassword}
                      </Button>
                    </div>
                  </form>
                )}
              </>
            )}
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
    </>
  );
}
