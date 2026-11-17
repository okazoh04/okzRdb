import { useCallback, useMemo, useState } from "react";
import type { ReactNode } from "react";
import { I18nContext } from "./i18n";
import type { I18nContextValue, Locale } from "./i18n";
import { dictFor, loadLocale, saveLocale, setActiveLocale, tpl } from "./i18n";

// 言語の状態を持ち、子に配る。切り替えたら保存し、辞書を差し替える
export function I18nProvider({ children }: { children: ReactNode }) {
  const [locale, setLocaleState] = useState<Locale>(() => {
    const l = loadLocale();
    setActiveLocale(l);
    return l;
  });

  const setLocale = useCallback((l: Locale) => {
    setActiveLocale(l);
    saveLocale(l);
    setLocaleState(l);
  }, []);

  const value = useMemo<I18nContextValue>(
    () => ({ locale, setLocale, t: dictFor(locale), tpl }),
    [locale, setLocale],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}
