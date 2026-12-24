// The sizes a page of the browser can have, and the fields for one: its panel and the settings use them.
import { signal, Text, untracked, View } from "nsh";
import { Browser, type BrowserSize } from "vanish-native";
import { Input } from "../ui";

export interface Box {
  width: number;
  height: number;
}

const LEAST = 240;
const MOST = 3840;
const AREA = 3840 * 2160;

export const isPageSize = (width: number, height: number) =>
  Number.isInteger(width) && Number.isInteger(height) && Math.min(width, height) >= LEAST && Math.max(width, height) <= MOST && width * height <= AREA;

const clamp = (value: number, least: number, most: number) => Math.min(most, Math.max(least, value));

/** The nearest size there can be. With a ratio (width by height) the side that was changed decides. */
export function fitPageSize(width: number, height: number, ratio: number | null = null, side: "width" | "height" = "width"): Box {
  if (ratio !== null) {
    const widest = Math.floor(Math.min(MOST, MOST * ratio, Math.sqrt(AREA * ratio)));
    const narrowest = Math.ceil(Math.max(LEAST, LEAST * ratio));
    const wide = clamp(Math.round(side === "width" ? width : height * ratio), narrowest, widest);
    return { width: wide, height: clamp(Math.round(side === "width" ? wide / ratio : height), LEAST, Math.min(MOST, Math.floor(AREA / wide))) };
  }
  const wide = clamp(Math.round(width), LEAST, MOST);
  const high = clamp(Math.round(height), LEAST, MOST);
  if (wide * high <= AREA) return { width: wide, height: high };
  return side === "width" ? { width: Math.floor(AREA / high), height: high } : { width: wide, height: Math.floor(AREA / wide) };
}

/** The device turned on its side, or back. */
export const turnedPage = (size: BrowserSize): BrowserSize => ({ ...size, width: size.height, height: size.width });

const FREE = "responsive";
const devices = Browser.devices();

/** The devices, after a size of one's own. */
export const pageSizeOptions = [
  { value: FREE, label: "Responsive" },
  ...devices.map((device) => ({ value: device.id, label: device.name, description: `${device.width} × ${device.height}`, group: device.kind === "phone" ? "Phones" : "Tablets" })),
];
export const pageSizeOption = (size: BrowserSize) => (devices.some((device) => device.id === size.device) ? size.device! : FREE);
/** The size an option stands for; "Responsive" keeps the one there is. */
export function pageSizeOf(option: string, now: Box): BrowserSize {
  const device = devices.find((item) => item.id === option);
  return device ? { width: device.width, height: device.height, device: device.id } : { width: now.width, height: now.height };
}

/** The two sides of a size. What is typed counts on Enter or when a field is left. */
export function PageSizeFields(props: { size: BrowserSize; name: string; ratio?: number | null; onChange: (size: BrowserSize) => void }) {
  const typed = signal<{ width: string; height: string } | null>(null);
  const shown = () => typed() ?? { width: String(props.size.width), height: String(props.size.height) };
  const valid = () => isPageSize(Number(shown().width), Number(shown().height));
  const type = (side: "width" | "height", value: string) => {
    const next = { ...untracked(shown), [side]: value };
    const ratio = props.ratio ?? null;
    // The other side follows while the shape is kept.
    if (ratio !== null && /^\d+$/.test(value) && Number(value) > 0) {
      const box = fitPageSize(Number(value), Number(value), ratio, side);
      next[side === "width" ? "height" : "width"] = String(side === "width" ? box.height : box.width);
    }
    typed.set(next);
  };
  const commit = () => {
    const now = untracked(() => (typed() && valid() ? shown() : null));
    typed.set(null);
    if (now && (Number(now.width) !== props.size.width || Number(now.height) !== props.size.height)) props.onChange({ width: Number(now.width), height: Number(now.height) });
  };
  const field = (side: "width" | "height") => (
    <Input
      class="w-15"
      size="compact"
      accessibilityLabel={`${props.name} ${side}`}
      invalid={typed() !== null && !valid()}
      value={shown()[side]}
      onChange={(value) => type(side, value)}
      onSubmit={commit}
      onBlur={commit}
      onKeyDown={(key) => {
        if (key === "Escape") typed.set(null);
      }}
    />
  );
  return (
    <View class="flex-row items-center gap-1">
      {field("width")}
      <Text class="text-xs text-muted-foreground">×</Text>
      {field("height")}
    </View>
  );
}
