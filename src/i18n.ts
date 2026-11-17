import { createContext, useContext } from "react";
import ja from "./locales/ja";
import en from "./locales/en";
import zhCN from "./locales/zh-CN";
import zhTW from "./locales/zh-TW";
import ko from "./locales/ko";
import ru from "./locales/ru";
import kk from "./locales/kk";
import es from "./locales/es";
import pt from "./locales/pt";
import fr from "./locales/fr";
import de from "./locales/de";
import it from "./locales/it";
import nl from "./locales/nl";
import sv from "./locales/sv";
import no from "./locales/no";
import ar from "./locales/ar";
import th from "./locales/th";
import vi from "./locales/vi";

// okzMongo と同じ 18 言語
export type Locale =
  | "ja" | "en" | "zh-CN" | "zh-TW" | "ko" | "ru" | "kk" | "es" | "pt"
  | "fr" | "de" | "it" | "nl" | "sv" | "no" | "ar" | "th" | "vi";

/** 辞書の型。基準は ja.ts（他の言語はこの形に合わせる。キーの漏れは型で検出される） */
export type Messages = typeof ja;

export const LOCALES: { value: Locale; label: string }[] = [
  { value: "ja", label: "日本語" },
  { value: "zh-CN", label: "中文（简体）" },
  { value: "zh-TW", label: "中文（繁體）" },
  { value: "ko", label: "한국어" },
  { value: "ru", label: "Русский" },
  { value: "kk", label: "Қазақша" },
  { value: "es", label: "Español" },
  { value: "pt", label: "Português" },
  { value: "fr", label: "Français" },
  { value: "de", label: "Deutsch" },
  { value: "it", label: "Italiano" },
  { value: "nl", label: "Nederlands" },
  { value: "sv", label: "Svenska" },
  { value: "no", label: "Norsk" },
  { value: "ar", label: "العربية" },
  { value: "th", label: "ไทย" },
  { value: "vi", label: "Tiếng Việt" },
  { value: "en", label: "English" },
];

const dict: Record<Locale, Messages> = {
  ja, en, "zh-CN": zhCN, "zh-TW": zhTW, ko, ru, kk, es, pt, fr, de, it, nl, sv, no, ar, th, vi,
};

const STORAGE_KEY = "okzrdb-locale";

// 今の言語の辞書。言語を切り替えたら setActiveLocale で差し替える。
// 画面のどこからでも t() で引けるように、モジュールに持つ（ポリシーの表示名など、フックの外でも使うため）
let activeLocale: Locale = "ja";
let active: Messages = ja;

export function setActiveLocale(l: Locale): void {
  activeLocale = l;
  active = dict[l];
  if (typeof document !== "undefined") {
    document.documentElement.lang = l;
    document.documentElement.dir = l === "ar" ? "rtl" : "ltr";
  }
}

export function currentLocale(): Locale {
  return activeLocale;
}

/** 今の言語の辞書を返す */
export function t(): Messages {
  return active;
}

export function dictFor(l: Locale): Messages {
  return dict[l];
}

export function tpl(str: string, vars: Record<string, string | number>): string {
  return str.replace(/\{(\w+)\}/g, (_, k) => String(vars[k] ?? ""));
}

/** ブラウザの言語から初期の言語を決める（対応しない言語は英語） */
export function detectLocale(): Locale {
  const lang = (typeof navigator !== "undefined" ? navigator.language : "en").toLowerCase();
  if (lang.startsWith("zh")) {
    return /tw|hk|hant/.test(lang) ? "zh-TW" : "zh-CN";
  }
  const base = lang.split("-")[0];
  const hit = LOCALES.find((l) => l.value === base);
  return hit ? hit.value : "en";
}

/** 保存された言語。無ければブラウザの言語 */
export function loadLocale(): Locale {
  try {
    const saved = localStorage.getItem(STORAGE_KEY) as Locale | null;
    if (saved && saved in dict) return saved;
  } catch {
    // localStorage が使えないときは検出に任せる
  }
  return detectLocale();
}

export function saveLocale(l: Locale): void {
  try {
    localStorage.setItem(STORAGE_KEY, l);
  } catch {
    // 保存できなくても、この回の表示は変わる
  }
}

export interface I18nContextValue {
  locale: Locale;
  setLocale: (l: Locale) => void;
  t: Messages;
  tpl: typeof tpl;
}

export const I18nContext = createContext<I18nContextValue>({
  locale: "ja",
  setLocale: () => {},
  t: ja,
  tpl,
});

export function useI18n(): I18nContextValue {
  return useContext(I18nContext);
}
