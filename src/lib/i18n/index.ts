import { addMessages, init, locale } from "svelte-i18n";
import { get } from "svelte/store";
import zhTW from "./locales/zh-TW.json";
import type { AppError } from "$lib/types";

export const SUPPORTED_LOCALES = [
  { id: "zh-TW", label: "繁體中文" },
  { id: "en", label: "English" },
] as const;
export const DEFAULT_LOCALE = "zh-TW";

addMessages("zh-TW", zhTW);

const initializedLocales = new Set<string>(["zh-TW"]);
let initialized = false;

export function setupI18n(initialLocale: string = DEFAULT_LOCALE) {
  if (initialized) return;
  initialized = true;
  const safeLocale = SUPPORTED_LOCALES.some((l) => l.id === initialLocale)
    ? initialLocale
    : DEFAULT_LOCALE;
  void init({
    fallbackLocale: DEFAULT_LOCALE,
    initialLocale: safeLocale,
  });
}

export async function ensureLocaleLoaded(id: string) {
  if (initializedLocales.has(id)) return;
  // 之後新增語系時，在此動態 import 並 addMessages
  const modules = import.meta.glob(["./locales/*.json", "!./locales/zh-TW.json"]);
  const loader = modules[`./locales/${id}.json`];
  if (!loader) return;
  const mod = (await loader()) as { default: Parameters<typeof addMessages>[1] };
  addMessages(id, mod.default);
  initializedLocales.add(id);
}

export function currentLocale(): string {
  return get(locale) ?? DEFAULT_LOCALE;
}

export type TranslationValues = Record<
  string,
  string | number | boolean | Date | null | undefined
>;
export type TranslateFn = (key: string, options?: { values?: TranslationValues }) => string;

export function translateError(err: AppError | null | undefined, t: TranslateFn): string {
  if (!err) return "";
  const key = `errors.${err.code}`;
  const translated = t(key, { values: (err.params ?? {}) as TranslationValues });
  if (translated && translated !== key) {
    return translated;
  }
  return err.message || t("errors.UNKNOWN");
}
