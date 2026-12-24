// A picture in its own size and shape, up to a limit.
import { Image, signal } from "nsh";
import { cx } from "./cx";

interface Size {
  width: number;
  height: number;
}

/** NSH knows the size of a picture from an address only once it is loaded, and lays it out without any until it is told. */
export function FittedImage(props: { src: string; most?: Partial<Size>; /** Its place until it is loaded. */ before?: Size; class?: string; accessibilityLabel?: string; onError?: () => void }) {
  const natural = signal<Size | null>(null);
  const style = () => {
    const now = natural();
    if (!now?.width || !now.height) return props.before ?? { width: 1, height: 1 };
    const scale = Math.min(1, (props.most?.width ?? Infinity) / now.width, (props.most?.height ?? Infinity) / now.height);
    return { width: now.width * scale, aspectRatio: now.width / now.height };
  };
  return <Image src={props.src} class={cx("max-w-full object-contain", props.class)} style={style()} accessibilityLabel={props.accessibilityLabel} onLoad={(event) => natural.set(event.size)} onError={props.onError} />;
}
