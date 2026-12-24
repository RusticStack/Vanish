// Pictures in messages, and the large view of them.
import { Image, keymap, signal, Text, View } from "nsh";
import { Dialog as Base } from "nsh/base";
import { Button, cx, Icon } from "../../ui";
import type { ChatView } from "./view";

/** Whether the app can load it: from the web, or data in the text itself. */
export const loadable = (src: string) => /^(https?:|data:image\/|file:)/i.test(src);

export function Picture(props: { view: ChatView; src: string; name: string; class?: string; gallery?: readonly { name: string; src: string }[] }) {
  const failed = signal(false);
  const label = () => props.name || "image";
  return (
    <If
      when={loadable(props.src) && !failed()}
      else={
        <View class="flex-row items-center gap-1.5 self-start rounded-md border border-border bg-muted px-2 py-1">
          <Icon name="triangle-alert" size="sm" />
          <Text class="text-xs text-muted-foreground">{`Image unavailable${props.name ? ` · ${props.name}` : ""}`}</Text>
        </View>
      }
    >
      <View
        role="button"
        accessibilityLabel={`Preview ${label()}`}
        class="max-w-full self-start rounded-lg focus-visible:ring-2 focus-visible:ring-ring"
        onPress={() => {
          const images = props.gallery ?? [{ name: props.name, src: props.src }];
          props.view.gallery.set({ images, at: Math.max(0, images.findIndex((image) => image.src === props.src)) });
        }}
      >
        <Image src={props.src} class={cx("object-contain max-h-120 max-w-120 rounded-lg border border-border", props.class)} onError={() => failed.set(true)} />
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
        <If when={shown()}>
          {(shown) => (
            <View class={cx("h-full w-full transition-transform duration-200 motion-reduce:transition-none", twice() && "scale-200")} onPress={() => twice.set(!twice())}>
              <Image src={shown().src} class="h-full w-full object-contain" />
            </View>
          )}
        </If>
      </View>
    </Base>
  );
}
