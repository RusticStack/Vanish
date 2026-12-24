// An image file, fitted to the panel or zoomed.
import { computed, Image, Scroll, signal, Text, untracked, View, type ScrollRef } from "nsh";
import { Button, ContextMenu, type MenuEntry } from "../../ui";
import { NoPreview } from "./notices";

const MIN = 0.05;
const MAX = 8;
const STEP = 1.25;
const MARGIN = 32;

export function ImageView(props: {
  url: string;
  name: string;
  /** What a right click on it offers. */
  menu?: readonly MenuEntry[];
  /** Shows it over the whole app. */
  onEnlarge?: () => void;
}) {
  const size = signal<{ width: number; height: number } | null>(null);
  const box = signal({ width: 0, height: 0 });
  const failure = signal<string | null>(null);
  /** Null: as large as fits, never larger than it is. */
  const zoom = signal<number | null>(null);
  let view: ScrollRef | undefined;
  const fitted = computed(() => {
    const now = size();
    if (!now || box().width === 0) return 1;
    return Math.min(1, Math.max(MIN, Math.min((box().width - MARGIN) / now.width, (box().height - MARGIN) / now.height)));
  });
  const scale = () => zoom() ?? fitted();
  const to = (next: number) => zoom.set(Math.min(MAX, Math.max(MIN, next)));
  const step = (up: boolean) => to(untracked(scale) * (up ? STEP : 1 / STEP));
  return (
    <View class="min-h-0 flex-1">
      <View class="h-9 flex-row items-center gap-1 border-b border-border/60 px-3">
        <Text class="flex-1 text-xs text-muted-foreground">{size() ? `${size()!.width} × ${size()!.height}` : failure() ? "" : "Loading image…"}</Text>
        <Button variant="ghost" size="icon-xs" icon="minus" accessibilityLabel="Zoom out" hint="Zoom out" disabled={!size() || scale() <= MIN} onPress={() => step(false)} />
        <Text class="w-10 text-center text-xs text-muted-foreground tabular-nums">{`${Math.round(scale() * 100)}%`}</Text>
        <Button variant="ghost" size="icon-xs" icon="plus" accessibilityLabel="Zoom in" hint="Zoom in" disabled={!size() || scale() >= MAX} onPress={() => step(true)} />
        <Button variant="ghost" size="icon-xs" icon="scan" accessibilityLabel="Fit image" hint="Fit image" selected={zoom() === null} disabled={!size()} onPress={() => zoom.set(null)} />
        <Button variant="ghost" size="icon-xs" icon="maximize" accessibilityLabel="Actual image size" hint="Actual size" selected={scale() === 1} disabled={!size()} onPress={() => zoom.set(1)} />
        <If when={props.onEnlarge}>
          <Button variant="ghost" size="icon-xs" icon="maximize-2" accessibilityLabel="Open in a window over the app" hint="Enlarge" disabled={failure() !== null} onPress={() => props.onEnlarge?.()} />
        </If>
      </View>
      <If when={failure() === null} else={<NoPreview title="The image could not be loaded" text={failure() ?? ""} />}>
        <View
          class="min-h-0 flex-1"
          onLayout={(event) => box.set({ width: event.bounds.size.width, height: event.bounds.size.height })}
          onWheel={(event) => {
            if (event.modifiers.control && event.delta.y !== 0) step(event.delta.y < 0);
          }}
        >
          <Scroll ref={(ref: ScrollRef) => (view = ref)} class="min-h-0 flex-1" contentClass="min-h-full" contentStyle={{ minHeight: box().height }}>
            <Scroll horizontal class="w-full flex-1" contentStyle={{ minWidth: box().width, alignItems: "center", justifyContent: "center" }}>
              <ContextMenu
                disabled={!props.menu}
                items={props.menu ?? []}
                trigger={
                  <Image
                    src={props.url}
                    testID="picture"
                    accessibilityLabel={props.name}
                    style={{ width: (size()?.width ?? 1) * scale(), height: (size()?.height ?? 1) * scale() }}
                    onLoad={(event) => size.set(event.size)}
                    onError={(event) => failure.set(event.message)}
                  />
                }
              />
            </Scroll>
          </Scroll>
        </View>
      </If>
    </View>
  );
}
