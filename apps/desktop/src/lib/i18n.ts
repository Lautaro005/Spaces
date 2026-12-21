// Spanish strings are the keys; `en.ts` has the English for each one.
import { EN } from "./en";

export type Lang = "es" | "en";
let lang: Lang = "es";

export function setLang(l: Lang) {
  lang = l;
  document.documentElement.lang = l;
}

export const getLang = () => lang;

export function t(s: string, vars?: Record<string, string | number>): string {
  let r = lang === "en" ? EN[s] ?? s : s;
  if (vars) for (const [k, v] of Object.entries(vars)) r = r.split(`{${k}}`).join(String(v));
  return r;
}

/** Picks the Spanish or English field of something the server sends in both. */
export const pick = (es: string, en: string) => (lang === "en" ? en || es : es);

export function applyTheme(theme: string) {
  if (theme === "light" || theme === "dark") document.documentElement.dataset.theme = theme;
  else delete document.documentElement.dataset.theme;
}
