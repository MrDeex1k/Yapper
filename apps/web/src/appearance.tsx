import { useState } from "react";
import { SlidersHorizontal } from "lucide-react";
import { messages, type Locale } from "@yapper/i18n";
import { Button, Popover } from "@yapper/ui";

const defaults = { dense: false, neutral: false };
type Appearance = typeof defaults;
const key = "yapper.appearance";

export function readAppearance(): Appearance {
  try {
    const value = JSON.parse(localStorage.getItem(key) ?? "{}");
    return { dense: value?.dense === true, neutral: value?.neutral === true };
  } catch {
    return defaults;
  }
}

export function useAppearance() {
  const [value, setValue] = useState(readAppearance);
  function save(next: Appearance) {
    setValue(next);
    try {
      localStorage.setItem(key, JSON.stringify(next));
    } catch {
      // The preference still applies while this workspace is open.
    }
  }
  return [value, save] as const;
}

export function AppearanceMenu({
  locale,
  value,
  onChange,
}: {
  locale: Locale;
  value: Appearance;
  onChange: (next: Appearance) => void;
}) {
  const t = messages[locale];
  return (
    <Popover.Root>
      <Popover.Trigger
        render={<Button size="icon" variant="ghost" />}
        aria-label={t.appearance}
        title={t.appearance}
      >
        <SlidersHorizontal size={17} aria-hidden="true" />
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner
          side="top"
          align="end"
          sideOffset={6}
          collisionPadding={8}
          className="catalog-menu-position"
        >
          <Popover.Popup className="catalog-menu appearance-menu" aria-label={t.appearance}>
            <strong>{t.appearance}</strong>
            <label>
              <input
                type="checkbox"
                checked={value.dense}
                onChange={(event) => onChange({ ...value, dense: event.target.checked })}
              />
              {t.denseChat}
            </label>
            <label>
              <input
                type="checkbox"
                checked={value.neutral}
                onChange={(event) => onChange({ ...value, neutral: event.target.checked })}
              />
              {t.neutralAvatars}
            </label>
            <Button
              size="sm"
              variant="ghost"
              disabled={!value.dense && !value.neutral}
              onClick={() => onChange(defaults)}
            >
              {t.resetAppearance}
            </Button>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}
