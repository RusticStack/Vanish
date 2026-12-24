// Pictures in messages, and the large view of them.
import { Image, keymap, signal, Text, Video, View } from "nsh";
import { Dialog as Base } from "nsh/base";
import { attempt } from "../../shell/api";
import { Button, cx, Icon, tooltip } from "../../ui";
import { loading, save, type Asset } from "./assets";
import { openLink } from "./links";
import type { ChatView } from "./view";

/** Opens a picture large, with those beside it. */
export function show(view: ChatView, asset: Asset, beside: readonly Asset[] = [asset]) {
  view.gallery.set({ images: beside, at: Math.max(0, beside.findIndex((other) => other.at === asset.at && other.index === asset.index)) });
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
          <Playable name={name()} class="aspect-video w-full max-w-120 rounded-lg" onPress={() => show(props.view, props.asset)} />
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

export function Picture(props: { view: ChatView; asset: Asset; beside?: readonly Asset[]; class?: string; size?: { width: number; height: number } | null; /** In place of the large view. */ onPress?: () => void }) {
  const picture = loading(props.view, () => props.asset);
  const label = () => props.asset.name || "image";
  return (
    <If
      when={!picture.failed()}
      else={
        <View class="flex-row items-center gap-1.5 self-start rounded-md border border-border bg-muted px-2 py-1" tooltip={tooltip(props.asset.kind === "output" ? label() : props.asset.at.slice(0, 200))}>
          <Icon name="triangle-alert" size="sm" />
          <Text class="text-xs text-muted-foreground">{`Image unavailable${props.asset.name ? ` · ${props.asset.name}` : ""}`}</Text>
        </View>
      }
    >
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
    </If>
  );
}

/** What the large view shows. */
function Large(props: { view: ChatView; asset: Asset; twice: boolean; onPress: () => void }) {
  const picture = loading(props.view, () => props.asset);
  return (
    <If when={!picture.failed()} else={<Text class="text-sm text-white">{`${props.asset.media ? "File" : "Image"} unavailable. The file may have been moved or deleted.`}</Text>}>
      {props.asset.media ? (
        <View class={props.asset.media === "audio" ? "h-20 w-full max-w-140" : "h-full w-full"} onPress={() => {}}>
          <If when={picture.src()}>{(src) => <Video src={src()} controls class="h-full w-full object-contain" onError={picture.onError} />}</If>
        </View>
      ) : (
        <View class={cx("h-full w-full transition-transform duration-200 motion-reduce:transition-none", props.twice && "scale-200")} onPress={props.onPress}>
          <If when={picture.src()}>{(src) => <Image src={src()} class="h-full w-full object-contain" onError={picture.onError} />}</If>
        </View>
      )}
    </If>
  );
}

// Mounted while the pictures are open, so the arrows are free otherwise.
function Arrows(props: { step: (by: number) => void }) {
  keymap.bind("left", () => props.step(-1));
  keymap.bind("right", () => props.step(1));
  return null;
}

/** One picture over the whole window; the arrows go through the others. */
export function GalleryDialog(props: { view: ChatView }) {
  const open = () => props.view.gallery();
  const shown = () => open()?.images[open()!.at];
  const twice = signal(false);
  const step = (by: number) => {
    const now = open();
    if (!now || now.images.length < 2) return;
    twice.set(false);
    props.view.gallery.set({ ...now, at: (now.at + by + now.images.length) % now.images.length });
  };
  const close = () => {
    twice.set(false);
    props.view.gallery.set(null);
  };
  return (
    <Base
      open={open() !== null}
      onOpenChange={(event) => {
        if (!event.open) close();
      }}
      animation="fade"
      accessibilityLabel="Expanded image preview"
      backdropClass="bg-backdrop"
      class="m-auto h-[92%] w-[92%] gap-2"
    >
      <Arrows step={step} />
      <View class="min-h-8 flex-row items-center gap-2">
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-white">
          {shown() ? `${shown()!.name || "Image"}${open()!.images.length > 1 ? ` (${open()!.at + 1}/${open()!.images.length})` : ""}` : ""}
        </Text>
        <If when={(open()?.images.length ?? 0) > 1}>
          <View class="flex-row">
            <Button variant="ghost" size="icon" icon="chevron-left" accessibilityLabel="Previous media" onPress={() => step(-1)} />
            <Button variant="ghost" size="icon" icon="chevron-right" accessibilityLabel="Next media" onPress={() => step(1)} />
          </View>
        </If>
        <If when={shown() && shown()!.kind !== "web"}>
          <Button variant="ghost" size="icon" icon="download" accessibilityLabel="Save a copy" hint="Save a copy" onPress={() => void attempt("Could not save the file", save(props.view, shown()!))} />
        </If>
        <Button variant="ghost" size="icon" icon="x" accessibilityLabel="Close image preview" onPress={close} />
      </View>
      <View class="min-h-0 flex-1 items-center justify-center overflow-hidden" onPress={close} accessibilityElementsHidden>
        <Each of={shown() ? [shown()!] : []} key={(asset) => `${asset.kind} ${asset.at} ${asset.index ?? 0}`}>
          {(asset) => <Large view={props.view} asset={asset()} twice={twice()} onPress={() => twice.set(!twice())} />}
        </Each>
      </View>
    </Base>
  );
}
