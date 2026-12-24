// Pictures and videos in messages.
import { Image, Text, View } from "nsh";
import { Button, ContextMenu, cx, Icon, tooltip } from "../../ui";
import { isWebPage, loading, mediaMenu, type Asset } from "./assets";
import { openLink } from "./links";
import { TextButton } from "./parts";
import type { ChatView } from "./view";
import { openWeb } from "./web";

/** Opens a picture large, with those beside it. */
export function show(view: ChatView, asset: Asset, beside: readonly Asset[] = [asset]) {
  const at = beside.findIndex((other) => other.at === asset.at && other.index === asset.index);
  view.gallery.set(at < 0 ? { images: [asset], at: 0 } : { images: beside, at });
}

/** A picture of a text is at most this wide and high. */
const LARGEST = 480;

/** What an address of a text shows: a picture, or the way to play a video or sound. */
export function Media(props: { view: ChatView; asset: Asset; beside?: readonly Asset[]; size?: { width: number; height: number }; /** Where the picture leads when it is a link. */ link?: string }) {
  const name = () => props.asset.name || props.asset.at.split(/[\\/]/).at(-1)!;
  const size = () => {
    if (!props.size?.width || !props.size.height) return null;
    const scale = Math.min(1, LARGEST / props.size.width, LARGEST / props.size.height);
    return { width: Math.round(props.size.width * scale), height: Math.round(props.size.height * scale) };
  };
  return (
    <If when={props.asset.media} else={<Picture view={props.view} asset={props.asset} beside={props.beside} size={size()} onPress={props.link === undefined ? undefined : () => openLink(props.view, props.link!)} />}>
      {(media) => (
        <If when={media() === "video"} else={<Button variant="outline" size="sm" icon="play" class="self-start" label={name()} onPress={() => show(props.view, props.asset)} />}>
          <ContextMenu items={mediaMenu(props.view, props.asset)} trigger={<Playable name={name()} class="aspect-video w-full max-w-120 rounded-lg" onPress={() => show(props.view, props.asset)} />} />
        </If>
      )}
    </If>
  );
}

/** Stands for a video until it is played, in the large view. */
export function Playable(props: { name: string; class: string; onPress: () => void }) {
  return (
    <View role="button" accessibilityLabel={`Play ${props.name}`} class={cx("items-center justify-center gap-2 bg-black focus-visible:ring-2 focus-visible:ring-ring", props.class)} onPress={props.onPress}>
      <View class="size-8 items-center justify-center rounded-full bg-white/16">
        <Icon name="play" class="tint-white" />
      </View>
      <Text class="max-w-full truncate px-2 text-2xs text-white/70">{props.name}</Text>
    </View>
  );
}

/** The way to a picture of the web that cannot be shown here. */
export const Original = (props: { asset: Asset }) => (
  <If when={isWebPage.test(props.asset.at)}><TextButton label="Open original" onPress={() => void openWeb(props.asset.at)} /></If>
);

export function Picture(props: { view: ChatView; asset: Asset; beside?: readonly Asset[]; class?: string; size?: { width: number; height: number } | null; /** In place of the large view. */ onPress?: () => void }) {
  const picture = loading(props.view, () => props.asset);
  const label = () => props.asset.name || "image";
  return (
    <If
      when={!picture.failed()}
      else={
        <ContextMenu
          class="max-w-full self-start"
          items={mediaMenu(props.view, props.asset)}
          trigger={
            <View class="max-w-full flex-row items-center gap-1.5 self-start rounded-md border border-border bg-muted px-2 py-1" tooltip={tooltip(props.asset.kind === "output" ? label() : props.asset.at.slice(0, 200))}>
              <Icon name="triangle-alert" size="sm" />
              <Text class="min-w-0 shrink truncate text-xs text-muted-foreground">{`Image unavailable${props.asset.name ? ` · ${props.asset.name}` : ""}`}</Text>
              <Original asset={props.asset} />
            </View>
          }
        />
      }
    >
      <ContextMenu
        class="max-w-full self-start"
        items={mediaMenu(props.view, props.asset)}
        trigger={
          <View
            role="button"
            accessibilityLabel={props.onPress ? label() : `Preview ${label()}`}
            class="max-w-full self-start rounded-lg focus-visible:ring-2 focus-visible:ring-ring"
            style={props.size ?? undefined}
            onPress={() => (props.onPress ? props.onPress() : show(props.view, props.asset, props.beside))}
          >
            <If when={picture.src()} else={<View class={cx("rounded-lg bg-muted/60", props.size ? "h-full w-full" : "h-32 w-56 max-w-full")} accessibilityLabel="Loading image" />}>
              {(src) => <Image src={src()} class={cx("rounded-lg border border-border object-contain", props.size ? "h-full w-full" : "max-h-120 max-w-120", props.class)} onError={picture.onError} />}
            </If>
          </View>
        }
      />
    </If>
  );
}
