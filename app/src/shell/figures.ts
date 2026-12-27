// Money and tokens as text.

const grouped = (digits: string) => digits.replace(/\B(?=(\d{3})+(?!\d))/g, ",");

/** "$1,234.56" */
export function dollars(value: number): string {
  const [whole, cents] = Math.abs(value).toFixed(2).split(".");
  return `${value < 0 ? "-" : ""}$${grouped(whole!)}.${cents}`;
}

/** "12,345" */
export const count = (value: number) => `${value < 0 ? "-" : ""}${grouped(String(Math.abs(Math.round(value))))}`;

const units = ["K", "M", "B", "T"];

/** "1.23M", three digits at most. */
export function tokens(value: number): string {
  const size = Math.abs(value);
  if (Math.round(size) < 1000) return count(value);
  let unit = 0;
  // The unit is chosen after rounding, so 999,999 reads "1M" and not "1000K".
  while (size / 1000 ** (unit + 1) >= 999.5 && unit < units.length - 1) unit += 1;
  const scaled = size / 1000 ** (unit + 1);
  const digits = scaled >= 100 ? 0 : scaled >= 10 ? 1 : 2;
  return `${value < 0 ? "-" : ""}${scaled.toFixed(digits).replace(/\.?0+$/, digits > 0 ? "" : "$&")}${units[unit]}`;
}
