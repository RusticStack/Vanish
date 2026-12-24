// Pictures the agent looked at, and pages of its own that Vanish does not draw.
import { Text, View } from "nsh";
import type { ChatImages } from "vanish-native";
import { openFile } from "../../shell/files";
import { Icon, tooltip, type IconName } from "../../ui";
import { LineIcon } from "./parts";
import type { ChatView } from "./view";

const nameOf = (path: string) => path.split(/[/\\]/).at(-1) || path;

export function Images(props: { view: ChatView; images: ChatImages }) {
  return (
    <View class="w-full select-none flex-row flex-wrap gap-2 px-1 py-0.5" role="group" accessibilityLabel="Viewed images">
      <Each of={props.images.images} key={(image) => image.path}>
        {(image) => (
          <View
            role="button"
            class="group h-8 max-w-64 flex-row items-center gap-2 rounded-lg border border-border px-2 focus-visible:ring-2 focus-visible:ring-ring"
            accessibilityLabel={`Open ${nameOf(image().path)}`}
            tooltip={tooltip(image().path)}
            onPress={() => openFile(props.view.chat, image().path)}
          >
            <Icon name="image" size="sm" />
            <Text class="min-w-0 shrink truncate text-xs text-muted-foreground group-hover:text-foreground">{nameOf(image().path)}</Text>
          </View>
        )}
      </Each>
    </View>
  );
}

/** Stands where the agent showed a page or an app inside the chat. */
export const Leftover = (props: { icon: IconName; label: string }) => (
  <View class="min-h-6 w-full select-none flex-row items-center gap-1.5 px-0.5 py-0.5">
    <LineIcon name={props.icon} />
    <Text class="min-w-0 shrink truncate text-sm text-muted-foreground">{props.label}</Text>
  </View>
);
