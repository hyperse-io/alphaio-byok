import { appInfo, locale, Storage } from "nsh";
import { availableLocales, setLocale, t } from "nsh/i18n";
import type { SelectItem } from "nsh/base";

/** Where an explicit language choice lives; absent means follow the system. */
export const LOCALE_KEY = "alphaio-byok:locale";

export function localeStorageKey() {
  return appInfo().development ? `${LOCALE_KEY}:dev` : LOCALE_KEY;
}

/**
 * Each language's own name, as the system's language pickers write it. A tag
 * without a name here shows itself.
 */
const NAMES: Record<string, string> = {
  "en-US": "English",
  "zh-CN": "中文",
};

/** Stores the choice (`null` follows the system again) and applies it now. */
export async function chooseLocale(tag: string | null): Promise<void> {
  setLocale(tag);
  const key = localeStorageKey();
  await (tag === null ? Storage.removeItem(key) : Storage.setItem(key, tag));
}

/** Reads the explicitly saved locale tag, or `null` when following the system. */
export async function readLocale(): Promise<string | null> {
  const saved = await Storage.getItem(localeStorageKey());
  return saved && availableLocales().some((tag) => tag === saved) ? saved : null;
}

/**
 * The bundled language closest to the device's, or `null` when the device
 * already speaks one of them.
 *
 * A device tag does not have to equal a bundled one to be understood: macOS
 * reports `en-CN` for English on a China-configured machine, which matches no
 * bundle verbatim. Without this fallback `t()` finds no table and the first
 * screen draws raw keys (`nav.overview`) until the user picks a language by
 * hand.
 */
export function matchLocale(device: string): string | null {
  const bundled = availableLocales();
  if (!device) return null;
  if (bundled.includes(device)) return null;

  // Compare the primary subtag: `en-CN` and `en-US` both speak English, while
  // `zh-Hans-CN` reduces to `zh` and answers to `zh-CN`.
  const primaryOf = (tag: string) => tag.split(/[-_]/)[0]!.toLowerCase();
  const wanted = primaryOf(device);
  const sameLanguage = bundled.find((tag) => primaryOf(tag) === wanted);
  if (sameLanguage) return sameLanguage;

  // English is the table every bundle is expected to carry.
  return bundled.find((tag) => primaryOf(tag) === "en") ?? null;
}

/**
 * Applies a saved choice at launch, before the first screen draws. With no
 * saved choice the device's language is followed, falling back to the closest
 * bundled one so translations resolve on the very first draw.
 */
export async function restoreLocale() {
  const saved = await Storage.getItem(localeStorageKey());
  if (saved) {
    setLocale(saved);
    return;
  }
  const fallback = matchLocale(locale());
  if (fallback) setLocale(fallback);
}

const nameOf = (tag: string) => NAMES[tag] ?? tag;

/** What a language picker offers here: the system, then every bundled language. */
export function languageItems(): SelectItem[] {
  return [
    { value: "system", title: t("language.system") },
    ...availableLocales().map((tag) => ({ value: tag, title: nameOf(tag) })),
  ];
}

/** The chosen tag, or `"system"` while the app follows the device. */
export function localePreference(): string {
  const shown = locale();
  return availableLocales().some((tag) => tag === shown) ? shown : "system";
}