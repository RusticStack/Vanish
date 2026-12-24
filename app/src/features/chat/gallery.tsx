// The large view of a chat's pictures, videos and diagrams.
import { keymap, Text, untracked, Video, View } from "nsh";
import { Dialog as Base } from "nsh/base";
import { attempt, focusRegion } from "../../shell/api";
import { Button, ContextMenu, CoversWindow, Icon, tooltip, Zoomable, type IconName } from "../../ui";
import { takesMessages } from "./alone";
import { addToChat, isWebPage, loading, mediaMenu, type Asset } from "./assets";
import type { ChatView } from "./view";
import { openWeb } from "./web";

// Mounted while a video is open, whose own keys come first.
function Arrows(props: { step: (by: number) => void }) {
  keymap.bind("left", () => props.step(-1));
  keymap.bind("right", () => props.step(1));
  return null;
}

const Missing = (props: { view: ChatView; asset: Asset }) => (
  <View class="items-center gap-3" onPress={() => {}}>
    <Text class="text-sm text-white">{`${props.asset.media ? "File" : "Image"} unavailable. The file may have been moved or deleted.`}</Text>
    <If when={isWebPage.test(props.asset.at)}>
      <Button variant="outline" size="sm" icon="external-link" label="Open original" onPress={() => void openWeb(props.view, props.asset.at)} />
    </If>
  </View>
);

function Large(props: { view: ChatView; asset: Asset; onStep: (by: number) => void }) {
  const picture = loading(props.view, () => props.asset);
  const { asset } = props;
  return (
    <If when={!picture.failed()} else={<Missing view={props.view} asset={asset} />}>
      <ContextMenu
        class="h-full w-full items-center justify-center"
        items={mediaMenu(props.view, asset)}
        trigger={
          asset.media ? (
            <View class={asset.media === "audio" ? "h-20 w-full max-w-140" : "h-full w-full"} onPress={() => {}}>
              <Arrows step={props.onStep} />
              <If when={picture.src()}>{(src) => <Video src={src()} controls class="h-full w-full object-contain" onError={picture.onError} />}</If>
            </View>
          ) : (
            <View class="h-full w-full">
              <If when={picture.src()}>{(src) => <Zoomable src={src()} name={asset.name || "Image"} onError={picture.onError} onStep={props.onStep} />}</If>
            </View>
          )
        }
      />
    </If>
  );
}

/** On the dark backdrop, whatever the theme. */
const Press = (props: { icon: IconName; label: string; onPress: () => void }) => (
  <View
    role="button"
    class="size-8 shrink-0 items-center justify-center rounded-lg hover:bg-white/10 focus-visible:ring-2 focus-visible:ring-ring"
    accessibilityLabel={props.label}
    tooltip={tooltip(props.label)}
    onPress={props.onPress}
  >
    <Icon name={props.icon} class="tint-white/90" />
  </View>
);

/** One picture or video over the whole window; the arrows go through those beside it. */
export function GalleryDialog(props: { view: ChatView }) {
  const open = () => props.view.gallery();
  const shown = () => open()?.images[open()!.at];
  const many = () => (open()?.images.length ?? 0) > 1;
  const step = (by: number) => {
    const now = untracked(open);
    if (now && now.images.length > 1) props.view.gallery.set({ ...now, at: (now.at + by + now.images.length) % now.images.length });
  };
  const close = () => props.view.gallery.set(null);
  const title = () => {
    const now = shown();
    if (!now) return "";
    const name = now.name || (now.media ? "Media" : "Image");
    return many() ? `${name} (${open()!.at + 1}/${open()!.images.length})` : name;
  };
  const add = async (asset: Asset) => {
    if (!(await attempt("Could not add the file to the chat", addToChat(props.view, asset)))) return;
    close();
    focusRegion("composer");
  };
  return (
    <Base
      open={open() !== null}
      onOpenChange={(event) => {
        if (!event.open) close();
      }}
      animation="fade"
      accessibilityLabel={shown()?.media ? "Expanded video preview" : "Expanded image preview"}
      backdropClass="bg-black/75"
      class="m-auto h-[92%] w-[92%] gap-2"
    >
      <CoversWindow />
      <View class="min-h-8 flex-row items-center gap-2 px-12">
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-white/90" accessibilityLiveRegion="polite">
          {title()}
        </Text>
        <If when={shown() && !(shown()!.kind === "web" && shown()!.media) && props.view.chat && takesMessages(props.view.chat) ? shown() : null}>
          {(asset) => <Press icon="message-square-plus" label="Add to chat" onPress={() => void add(asset())} />}
        </If>
        <Press icon="x" label={shown()?.media ? "Close video preview" : "Close image preview"} onPress={close} />
      </View>
      <View class="min-h-0 flex-1 flex-row items-center gap-2">
        <View class="w-10 items-center">
          <If when={many()}><Press icon="chevron-left" label="Previous media" onPress={() => step(-1)} /></If>
        </View>
        <View class="h-full min-w-0 flex-1 items-center justify-center" onPress={close}>
          <Each of={shown() ? [shown()!] : []} key={(asset) => `${asset.kind} ${asset.at} ${asset.index ?? 0}`}>
            {(asset) => <Large view={props.view} asset={asset()} onStep={step} />}
          </Each>
        </View>
        <View class="w-10 items-center">
          <If when={many()}><Press icon="chevron-right" label="Next media" onPress={() => step(1)} /></If>
        </View>
      </View>
    </Base>
  );
}
