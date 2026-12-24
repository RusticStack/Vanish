// Small pieces that many rows share.
import { cleanup, Clipboard, Image, Scroll, signal, Text, View, type JSX, type PressEvent, type ScrollRef } from "nsh";
import type { ChatIcon, ChatLine, ChatLogo, ChatTime } from "vanish-native";
import { Button, cx, Icon, toast, tooltip, type IconName, type IconSize } from "../../ui";
import { once, type ChatView } from "./view";

/** Shown while the pointer is over the row or something in it has the focus. It keeps its room. */
export const onHover = "opacity-0 transition-opacity duration-200 group-hover:opacity-100 group-focus-within:opacity-100 motion-reduce:transition-none";

/** The text of the chat: 14 points with room between the lines. */
export const prose = "text-sm leading-relaxed";

/** The look of a work line's icon and words. */
export const looks: Record<ChatLine["look"], { icon: string; text: string }> = {
  quiet: { icon: "tint-muted-foreground", text: "text-muted-foreground" },
  failedCall: { icon: "tint-tool-error-icon/60", text: "text-muted-foreground" },
  notice: { icon: "tint-muted-foreground", text: "text-foreground/80" },
  warning: { icon: "tint-warning", text: "font-medium text-warning-foreground" },
  error: { icon: "tint-destructive", text: "font-medium text-destructive-foreground" },
};

/** An icon in the 24 point column all lines of work share. */
export function LineIcon(props: { name: ChatIcon | IconName; tint?: string; size?: IconSize; children?: JSX.Element }) {
  return (
    <View class="size-6 shrink-0 items-center justify-center">
      {props.children ?? <Icon name={props.name as IconName} size={props.size} class={props.tint} />}
    </View>
  );
}

/** The picture a tool has of its own; its icon when there is none or it does not load. */
export function ToolIcon(props: { logo?: ChatLogo | null; name: ChatIcon; tint?: string }) {
  const failed = signal<string | null>(null);
  // The app has no light window.
  const url = () => {
    const url = props.logo?.dark ?? props.logo?.url;
    return url === failed() ? null : url;
  };
  return (
    <LineIcon name={props.name}>
      <If when={url()} else={<Icon name={props.name} class={props.tint} />}>
        {(url) => <Image src={url()} class="size-4 rounded-sm object-contain" onError={() => failed.set(once(url))} />}
      </If>
    </LineIcon>
  );
}

export function Time(props: { time: ChatTime; class?: string }) {
  return (
    <View class={cx("shrink-0", props.class)} tooltip={tooltip(props.time.full)}>
      <Text class="select-none text-xs text-muted-foreground tabular-nums">{props.time.short}</Text>
    </View>
  );
}

/** Copies, and shows a check for a moment. */
export function CopyButton(props: { text: () => string | null | undefined; label: string; class?: string }) {
  const copied = signal(false);
  let timer: number | null = null;
  const stop = () => {
    if (timer !== null) clearTimeout(timer);
  };
  cleanup(stop);
  const copy = async () => {
    if ((await Clipboard.writeText(props.text() ?? "")) === "failed") {
      toast({ type: "error", title: "Failed to copy" });
      return;
    }
    copied.set(true);
    stop();
    timer = setTimeout(() => copied.set(false), 1000);
  };
  return (
    <Button
      variant="ghost-muted"
      size="icon-xs"
      icon={copied() ? "check" : "copy"}
      accessibilityLabel={copied() ? "Copied" : props.label}
      hint={copied() ? "Copied" : props.label}
      class={props.class}
      onPress={() => void copy()}
    />
  );
}

/** Text that is a button and looks like text. */
export function TextButton(props: { label: string; hint?: string; accessibilityLabel?: string; tone?: "muted" | "foreground" | "primary"; disabled?: boolean; class?: string; onPress: (event: PressEvent) => void }) {
  return (
    <View
      role="button"
      class={cx("group shrink-0 rounded-sm focus-visible:ring-2 focus-visible:ring-ring", props.disabled && "opacity-64", props.class)}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      tooltip={props.hint ? tooltip(props.hint) : undefined}
      onPress={props.onPress}
    >
      <Text
        class={cx(
          "select-none truncate",
          !props.disabled && "group-hover:underline",
          props.tone === "primary" ? "text-info-foreground" : props.tone === "foreground" ? "text-foreground" : "text-muted-foreground",
        )}
      >
        {props.label}
      </Text>
    </View>
  );
}

function parts(seconds: number): string {
  const [hours, minutes, rest] = [Math.floor(seconds / 3600), Math.floor((seconds % 3600) / 60), seconds % 60];
  return [hours > 0 && `${hours}h`, minutes > 0 && `${minutes}m`, (rest > 0 || minutes > 0) && `${rest}s`].filter(Boolean).join(" ");
}

/** Time that still runs: "0s", "5s", "2m 5s", "1h 2m 5s". */
export function elapsed(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  return seconds < 60 ? `${seconds}s` : parts(seconds);
}

/** What something took: "340ms", "1.2s", "2m 5s". */
export function took(ms: number): string {
  if (!(ms >= 0)) return "0ms";
  if (ms < 1000) return `${Math.max(1, Math.round(ms))}ms`;
  if (ms < 10_000) return `${Math.round(ms / 100) / 10}s`;
  return parts(Math.round(ms / 1000));
}

/** Counts up from a time of the chat's server while it is on screen. */
export function Counting(props: { view: ChatView; since: number; before?: string; class?: string }) {
  const now = clock();
  const passed = () => now() + props.view.state().clockAhead - props.since;
  return <Text class={cx("text-xs text-muted-foreground tabular-nums", props.class)}>{(props.before ?? "") + elapsed(passed())}</Text>;
}

/** The time now, once a second while the caller is on screen. */
export function clock() {
  const now = signal(Date.now());
  const timer = setInterval(() => now.set(Date.now()), 1000);
  cleanup(() => clearInterval(timer));
  return now;
}

// Within this of its end, a box keeps following it.
const NEAR = 8;

/** A box that scrolls and, while more comes, stays at its end unless the reader went elsewhere. */
export function Follow(props: { live: boolean; class?: string; contentClass?: string; height?: number | null; label: string; children: JSX.Element; onHeight?: (height: number) => void }) {
  let box: ScrollRef | null = null;
  let follows = true;
  return (
    <Scroll
      ref={(node: ScrollRef) => (box = node)}
      class={props.class}
      contentClass={props.contentClass}
      style={{ height: props.height ?? undefined }}
      accessibilityLabel={props.label}
      onLayout={(event) => props.onHeight?.(event.bounds.size.height)}
      onScroll={(event) => (follows = event.contentSize.height - event.offset.y - event.size.height <= NEAR)}
    >
      <View
        onLayout={() => {
          if (follows && props.live) box?.scrollToEnd({ animated: false });
        }}
      >
        {props.children}
      </View>
    </Scroll>
  );
}

/** A line for what is not there yet, or will not come. */
export const Quiet = (props: { children: JSX.Element; failed?: boolean }) => (
  <Text class={cx("text-xs", props.failed ? "text-destructive-foreground" : "italic text-muted-foreground")}>{props.children}</Text>
);
