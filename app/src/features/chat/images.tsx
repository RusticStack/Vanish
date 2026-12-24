// Pictures in messages, and the large view of them.
import { Image, keymap, signal, Text, View } from "nsh";
import { Dialog as Base } from "nsh/base";
import { Button, cx, Icon, tooltip } from "../../ui";
import { loading, type Asset } from "./assets";
import { once, type ChatView } from "./view";

/** Opens a picture large, with those beside it. */
export function show(view: ChatView, asset: Asset, beside: readonly Asset[] = [asset]) {
  view.gallery.set({ images: beside, at: Math.max(0, beside.findIndex((other) => other.at === asset.at && other.index === asset.index)) });
}

export function Picture(props: { view: ChatView; asset: Asset; beside?: readonly Asset[]; class?: string; size?: { width: number; height: number } | null }) {
  const picture = loading(props.view, once(() => props.asset));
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
        accessibilityLabel={`Preview ${label()}`}
        class="max-w-full self-start rounded-lg focus-visible:ring-2 focus-visible:ring-ring"
        style={props.size ?? undefined}
        onPress={() => show(props.view, props.asset, props.beside)}
      >
        <If when={picture.src()} else={<View class={cx("rounded-lg bg-muted/60", props.size ? "h-full w-full" : "h-32 w-56 max-w-full")} accessibilityLabel="Loading image" />}>
          {(src) => <Image src={src()} class={cx("rounded-lg border border-border object-contain", props.size ? "h-full w-full" : "max-h-120 max-w-120", props.class)} onError={picture.onError} />}
        </If>
      </View>
    </If>
  );
}

/** The picture of the large view. */
function Large(props: { view: ChatView; asset: Asset; twice: boolean; onPress: () => void }) {
  const picture = loading(props.view, once(() => props.asset));
  return (
    <If when={!picture.failed()} else={<Text class="text-sm text-white">Image unavailable. The file may have been moved or deleted.</Text>}>
      <View class={cx("h-full w-full transition-transform duration-200 motion-reduce:transition-none", props.twice && "scale-200")} onPress={props.onPress}>
        <If when={picture.src()}>{(src) => <Image src={src()} class="h-full w-full object-contain" onError={picture.onError} />}</If>
      </View>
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
