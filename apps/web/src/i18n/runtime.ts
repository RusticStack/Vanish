/** Undefined formats with the host locale, so a regional English browser keeps its own formats. */
export function getFormattingLocale(): string | undefined {
  return /^en(?:-|$)/i.test(navigator.languages[0] ?? "") ? undefined : "en";
}
