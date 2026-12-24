// Pictures and videos in messages.
import { Image, signal, Text, Video, View } from "nsh";
import { Button, ContextMenu, cx, FittedImage, Icon, tooltip, type MenuEntry } from "../../ui";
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
      {(media) => <Player view={props.view} asset={props.asset} media={media()} name={name()} />}
    </If>
  );
}

/** Plays a video or sound where it stands. It is loaded once someone wants it. */
function Player(props: { view: ChatView; asset: Asset; media: "video" | "audio"; name: string }) {
  const playing = signal(false);
  const video = () => props.media === "video";
  const items = (): MenuEntry[] => [...mediaMenu(props.view, props.asset), { label: "Open large", icon: "maximize-2", onSelect: () => show(props.view, props.asset) }];
  return (
    <ContextMenu
      class="max-w-full self-stretch"
      items={items()}
      trigger={
        <If
          when={playing()}
          else={
            <If when={video()} else={<Button variant="outline" size="sm" icon="play" class="self-start" label={props.name} accessibilityLabel={`Play ${props.name}`} onPress={() => playing.set(true)} />}>
              <Playable name={props.name} class="aspect-video w-full max-w-120 rounded-lg" onPress={() => playing.set(true)} />
            </If>
          }
        >
          <Playing view={props.view} asset={props.asset} class={video() ? "aspect-video max-w-120" : "h-12 max-w-120"} />
        </If>
      }
    />
  );
}

function Playing(props: { view: ChatView; asset: Asset; class: string }) {
  const file = loading(props.view, () => props.asset);
  return (
    <If when={!file.failed()} else={<Text class="text-xs text-muted-foreground">File unavailable. It may have been moved or deleted.</Text>}>
      <View class={cx("w-full overflow-hidden rounded-lg bg-black", props.class)}>
        <If when={file.src()}>{(src) => <Video src={src()} controls class="h-full w-full object-contain" onError={file.onError} />}</If>
      </View>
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
export const Original = (props: { view: ChatView; asset: Asset }) => (
  <If when={isWebPage.test(props.asset.at)}><TextButton label="Open original" onPress={() => void openWeb(props.view, props.asset.at)} /></If>
);

export function Picture(props: { view: ChatView; asset: Asset; beside?: readonly Asset[]; class?: string; size?: { width: number; height: number } | null; /** How large it may be when its size is not known. */ most?: { width?: number; height?: number }; /** In place of the large view. */ onPress?: () => void }) {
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
              <Original view={props.view} asset={props.asset} />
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
              {(src) => (
                <If
                  when={props.size}
                  else={<FittedImage src={src()} most={{ width: LARGEST, height: LARGEST, ...props.most }} before={{ width: 224, height: 128 }} class={cx("rounded-lg border border-border", props.class)} onError={picture.onError} />}
                >
                  <Image src={src()} class={cx("h-full w-full rounded-lg border border-border object-contain", props.class)} onError={picture.onError} />
                </If>
              )}
            </If>
          </View>
        }
      />
    </If>
  );
}
