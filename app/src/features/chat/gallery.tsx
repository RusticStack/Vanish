// The large view of a chat's pictures, videos and diagrams.
import { Image, keymap, signal, Text, untracked, Video, View } from "nsh";
import { Dialog as Base } from "nsh/base";
import { attempt, focusRegion } from "../../shell/api";
import { Button, ContextMenu, cx, Icon, tooltip, type IconName } from "../../ui";
import { takesMessages } from "./alone";
import { addToChat, isWebPage, loading, mediaMenu, type Asset } from "./assets";
import type { ChatView } from "./view";
import { openWeb } from "./web";

const LARGEST = 8;
/** How far an arrow key moves a picture that is larger than the window. */
const PAN = 40;
/** A mouse wheel's notch in points. */
const NOTCH = 40;
/** Moved this far, a press is a drag. */
const SLOP = 4;

interface Spot {
  x: number;
  y: number;
}

/** A picture's place: how much larger than fitted it is, and how far its middle is off. */
function placing(area: () => { width: number; height: number }) {
  const natural = signal<{ width: number; height: number } | null>(null);
  const zoom = signal(1);
  const off = signal<Spot>({ x: 0, y: 0 });
  const fitted = () => {
    const { width, height } = area();
    const now = natural();
    if (!now) return { width, height };
    const scale = Math.min(1, width / now.width, height / now.height);
    return { width: now.width * scale, height: now.height * scale };
  };
  const within = (spot: Spot, scale: number): Spot => {
    const { width, height } = fitted();
    const x = Math.max(0, (width * scale - area().width) / 2);
    const y = Math.max(0, (height * scale - area().height) / 2);
    return { x: Math.min(x, Math.max(-x, spot.x)), y: Math.min(y, Math.max(-y, spot.y)) };
  };
  /** The spot of the area at `at` stays where it is. */
  const to = (wanted: number, at?: Spot) =>
    untracked(() => {
      const next = Math.min(LARGEST, Math.max(1, wanted));
      const { width, height } = area();
      const from = at ? { x: at.x - width / 2, y: at.y - height / 2 } : { x: 0, y: 0 };
      const grown = next / zoom();
      const spot = within({ x: from.x - (from.x - off().x) * grown, y: from.y - (from.y - off().y) * grown }, next);
      zoom.set(next);
      off.set(spot);
    });
  return {
    natural,
    zoom,
    to,
    times: (factor: number, at?: Spot) => to(untracked(zoom) * factor, at),
    turn: (at?: Spot) => to(untracked(zoom) > 1 ? 1 : 2, at),
    move: (x: number, y: number) => untracked(() => off.set(within({ x: off().x + x, y: off().y + y }, zoom()))),
    style: () => {
      const { width, height } = fitted();
      const scale = zoom();
      return {
        left: (area().width - width * scale) / 2 + off().x,
        top: (area().height - height * scale) / 2 + off().y,
        width: width * scale,
        height: height * scale,
      };
    },
  };
}

function Zoomable(props: { src: string; name: string; onError: () => void; onStep: (by: number) => void }) {
  const area = signal({ width: 0, height: 0 });
  const place = placing(area);
  let held: Spot | null = null;
  let dragged = false;
  const large = () => untracked(place.zoom) > 1;
  keymap.bind({
    left: () => (large() ? place.move(PAN, 0) : props.onStep(-1)),
    right: () => (large() ? place.move(-PAN, 0) : props.onStep(1)),
    up: () => place.move(0, PAN),
    down: () => place.move(0, -PAN),
    "+": () => place.times(1.5),
    "=": () => place.times(1.5),
    "-": () => place.times(1 / 1.5),
    "0": () => place.to(1),
  });
  return (
    <View
      class="h-full w-full overflow-hidden"
      onLayout={(event) => {
        area.set({ width: event.bounds.size.width, height: event.bounds.size.height });
        place.to(1);
      }}
      onWheel={(event) => {
        const unit = event.deltaMode === "lines" ? NOTCH : 1;
        if (event.modifiers.control) place.times(Math.exp((-event.delta.y * unit) / 200), event.position);
        else place.move(-event.delta.x * unit, -event.delta.y * unit);
      }}
      onPinch={(event) => place.times(1 + event.delta, event.position)}
      onMouseMove={(event) => {
        if (event.pressedButton !== "left") {
          held = null;
          return;
        }
        if (held) {
          const [x, y] = [event.position.x - held.x, event.position.y - held.y];
          if (!dragged && Math.hypot(x, y) <= SLOP) return;
          dragged = true;
          place.move(x, y);
        } else dragged = false;
        held = event.position;
      }}
    >
      <View
        role="button"
        class={cx("absolute rounded-lg focus-visible:ring-2 focus-visible:ring-ring", place.zoom() > 1 ? "cursor-grab" : "cursor-zoom-in")}
        style={place.style()}
        accessibilityLabel={`${props.name}, zoomable image`}
        accessibilityHint="Click to zoom in or return to fit. Pinch or Ctrl+scroll to zoom, scroll or drag to pan. Use Enter to toggle zoom, plus or minus to zoom, and 0 to fit."
        accessibilityValue={{ text: `${Math.round(place.zoom() * 100)}% zoom` }}
        onPress={(event) => {
          if (dragged) {
            dragged = false;
            return;
          }
          const { left, top } = untracked(place.style);
          place.turn(event.clickCount > 0 ? { x: left + event.position.x, y: top + event.position.y } : undefined);
        }}
      >
        <Image src={props.src} class="h-full w-full rounded-lg object-contain" onLoad={(event) => place.natural.set(event.size)} onError={props.onError} />
      </View>
    </View>
  );
}

// Mounted while a video is open, whose own keys come first.
function Arrows(props: { step: (by: number) => void }) {
  keymap.bind("left", () => props.step(-1));
  keymap.bind("right", () => props.step(1));
  return null;
}

const Missing = (props: { asset: Asset }) => (
  <View class="items-center gap-3" onPress={() => {}}>
    <Text class="text-sm text-white">{`${props.asset.media ? "File" : "Image"} unavailable. The file may have been moved or deleted.`}</Text>
    <If when={isWebPage.test(props.asset.at)}>
      <Button variant="outline" size="sm" icon="external-link" label="Open original" onPress={() => void openWeb(props.asset.at)} />
    </If>
  </View>
);

function Large(props: { view: ChatView; asset: Asset; onStep: (by: number) => void }) {
  const picture = loading(props.view, () => props.asset);
  const { asset } = props;
  return (
    <If when={!picture.failed()} else={<Missing asset={asset} />}>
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
