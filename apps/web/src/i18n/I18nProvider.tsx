import { GTProvider } from "gt-react";
import { useSyncExternalStore, type ReactNode } from "react";

import { getFormattingLocale } from "./runtime";

function subscribeSystemLanguages(listener: () => void): () => void {
  window.addEventListener("languagechange", listener);
  return () => window.removeEventListener("languagechange", listener);
}

export function useFormattingLocale(): string | undefined {
  return useSyncExternalStore(subscribeSystemLanguages, getFormattingLocale);
}

export function I18nProvider({ children }: { readonly children: ReactNode }) {
  return <GTProvider>{children}</GTProvider>;
}
