// Pictures the agent looked at, and pages of its own that Vanish does not draw.
import { Text, View } from "nsh";
import type { ChatImages, ChatViewedImage } from "vanish-native";
import { Button, type IconName } from "../../ui";
import type { Asset } from "./assets";
import { Picture } from "./images";
import { LineIcon } from "./parts";
import type { ChatView } from "./view";

const nameOf = (path: string) => path.split(/[/\\]/).at(-1) || path;

/** Pictures of a row are at most this high. */
const HIGHEST = 160;

/** Its size on screen, known before it is loaded. */
function sizeOf(image: ChatViewedImage) {
  if (!image.width || !image.height) return null;
  const scale = Math.min(1, HIGHEST / image.height);
  return { width: Math.round(image.width * scale), height: Math.round(image.height * scale) };
}

export function Images(props: { view: ChatView; images: ChatImages }) {
  const all = (): Asset[] => props.images.images.map((image) => ({ kind: "file", at: image.path, name: nameOf(image.path) }));
  return (
    <View class="w-full select-none flex-row flex-wrap gap-2 px-1 py-0.5" role="group" accessibilityLabel="Viewed images">
      <Each of={props.images.images} key={(image) => image.path}>
        {(image, at) => (
          <If when={!image().pending} else={<View class="rounded-lg bg-muted/60" style={sizeOf(image()) ?? { width: 224, height: HIGHEST }} accessibilityLabel="Loading image" />}>
            <Picture view={props.view} asset={all()[at()]!} beside={all()} most={{ height: HIGHEST }} size={sizeOf(image())} />
          </If>
        )}
      </Each>
    </View>
  );
}

/** Stands where the agent showed a page or an app inside the chat. */
export const Leftover = (props: { icon: IconName; label: string; action?: string; onPress?: () => void }) => (
  <View class="min-h-6 w-full select-none flex-row items-center gap-1.5 px-0.5 py-0.5">
    <LineIcon name={props.icon} />
    <Text class="min-w-0 shrink truncate text-sm text-muted-foreground">{props.label}</Text>
    <If when={props.action}>{(action) => <Button variant="ghost-muted" size="xs" trailingIcon="external-link" label={action()} onPress={() => props.onPress?.()} />}</If>
  </View>
);
