// An attached picture or video over the whole window, and drawing on a picture.
import { Canvas, Image, keymap, OffscreenCanvas, Path2D, signal, Text, untracked, Video, View, type CanvasRenderingContext2D } from "nsh";
import { Dialog as Base, Radio, RadioGroup } from "nsh/base";
import { Button, cx, focusRing, Icon, Input, tooltip, Zoomable, type IconName } from "../../ui";
import { confirm } from "../../shell/dialogs";
import type { Attachment } from "./data";
import { arrowPath, hits, strokePath, type Mark, type Size, type Spot } from "./drawing";

type Tool = Mark["kind"] | "erase";
const tools: { tool: Tool; label: string; icon: IconName; key: string }[] = [
  { tool: "pen", label: "Draw", icon: "pencil", key: "d" },
  { tool: "arrow", label: "Arrow", icon: "arrow-up-right", key: "a" },
  { tool: "text", label: "Text", icon: "type", key: "t" },
  { tool: "erase", label: "Erase", icon: "eraser", key: "e" },
];

// They become part of the picture, so they do not follow the theme.
const colors = [
  { value: "#3b82f6", label: "Blue" },
  { value: "#ef4444", label: "Red" },
  { value: "#f59e0b", label: "Amber" },
  { value: "#22c55e", label: "Green" },
  { value: "#ffffff", label: "White" },
  { value: "#000000", label: "Black" },
];

/** On screen, in points. */
const LINE = 4;
const LETTERS = 20;
/** An arrow shorter than this many widths of its line is a click. */
const SHORTEST = 1;

const outlineOf = (color: string) => (color === "#000000" ? "rgba(255,255,255,0.85)" : "rgba(0,0,0,0.6)");
const fontOf = (size: number) => `600 ${size}px system-ui, sans-serif`;

function paint(canvas: CanvasRenderingContext2D, mark: Mark) {
  canvas.lineCap = "round";
  canvas.lineJoin = "round";
  if (mark.kind !== "text") {
    canvas.strokeStyle = mark.color;
    canvas.lineWidth = mark.width;
    canvas.stroke(new Path2D(mark.path));
    return;
  }
  canvas.font = fontOf(mark.size);
  canvas.textBaseline = "top";
  canvas.lineWidth = mark.size / 7;
  canvas.strokeStyle = outlineOf(mark.color);
  canvas.fillStyle = mark.color;
  canvas.strokeText(mark.text, mark.at.x, mark.at.y);
  canvas.fillText(mark.text, mark.at.x, mark.at.y);
}

/** The picture with its marks, as PNG. */
async function flatten(src: string, size: Size, marks: readonly Mark[]): Promise<Uint8Array> {
  const canvas = new OffscreenCanvas(size.width, size.height);
  const context = canvas.getContext("2d");
  context.drawImage(src, 0, 0, size.width, size.height);
  for (const mark of marks) paint(context, mark);
  return (await canvas.convertToBlob({ scale: 1 })).bytes();
}

const pngName = (name: string) => `${name.replace(/\.[^.]+$/, "")}.png`;

/** On the dark backdrop, whatever the theme. */
const Press = (props: { icon: IconName; label: string; keys?: string; onPress: () => void }) => (
  <View role="button" class={cx("size-8 shrink-0 items-center justify-center rounded-lg hover:bg-white/10", focusRing)} accessibilityLabel={props.label} tooltip={tooltip(props.label, props.keys)} onPress={props.onPress}>
    <Icon name={props.icon} class="tint-white/90" />
  </View>
);

// Mounted while no label is written: letters are text there.
function Keys(props: { onTool: (tool: Tool) => void; onUndo: () => void; onDone: () => void }) {
  keymap.bind(Object.fromEntries(tools.map(({ tool, key }) => [key, () => props.onTool(tool)])));
  keymap.bind({ "mod+z": () => props.onUndo(), enter: () => props.onDone() });
  return null;
}

interface Label {
  at: Spot;
  size: number;
  text: string;
}

function Drawing(props: {
  src: string;
  name: string;
  onDirty: (dirty: boolean) => void;
  onLeave: () => void;
  onDone: (bytes: Uint8Array | null) => Promise<void>;
}) {
  const area = signal<Size>({ width: 0, height: 0 });
  const natural = signal<Size | null>(null);
  const tool = signal<Tool>("pen");
  const color = signal(colors[0]!.value);
  const marks = signal<readonly Mark[]>([]);
  const before = signal<readonly (readonly Mark[])[]>([]);
  /** The line under the pointer. */
  const current = signal<Mark | null>(null);
  const label = signal<Label | null>(null);
  const saving = signal(false);
  const problem = signal<string | null>(null);

  const place = () => {
    const { width, height } = area();
    const size = natural() ?? { width, height };
    const scale = Math.min(1, width / size.width || 1, height / size.height || 1);
    const shown = { width: size.width * scale, height: size.height * scale };
    return { ...shown, left: (width - shown.width) / 2, top: (height - shown.height) / 2 };
  };
  /** Pixels of the picture for each point on screen. */
  const grain = () => (natural() ? natural()!.width / (place().width || 1) : 1);
  const show = (next: readonly Mark[]) => {
    marks.set(next);
    props.onDirty(next.length > 0);
  };
  const commit = (next: readonly Mark[]) => {
    before.update((all) => [...all, untracked(marks)]);
    show(next);
  };
  const finishLabel = () => {
    const written = untracked(label);
    label.set(null);
    const text = written?.text.trim();
    if (written && text) commit([...untracked(marks), { kind: "text", at: written.at, size: written.size, color: untracked(color), text }]);
  };
  const choose = (next: Tool) => {
    finishLabel();
    tool.set(next);
  };
  const dropLabel = () => {
    const open = untracked(label) !== null;
    if (open) label.set(null);
    return open;
  };
  keymap.bind("escape", () => {
    if (!dropLabel()) props.onLeave();
  });
  const undo = () => {
    if (dropLabel()) return;
    const last = untracked(before).at(-1);
    if (!last || untracked(saving)) return;
    before.update((all) => all.slice(0, -1));
    show(last);
  };
  const done = async () => {
    if (untracked(saving)) return;
    finishLabel();
    const [size, all] = [untracked(natural), untracked(marks)];
    if (!size || all.length === 0) return void props.onDone(null);
    saving.set(true);
    problem.set(null);
    try {
      await props.onDone(await flatten(props.src, size, all));
    } catch (error) {
      problem.set(`The drawing could not be saved. ${error instanceof Error ? error.message : String(error)}`);
    }
    saving.set(false);
  };

  let points: Spot[] = [];
  const spot = (event: { locationX: number; locationY: number }): Spot => ({ x: event.locationX * grain(), y: event.locationY * grain() });
  const line = (): Mark | null => {
    const width = LINE * grain();
    if (untracked(tool) === "pen") return { kind: "pen", color: untracked(color), width, points, path: strokePath(points) };
    const [from, to] = [points[0]!, points.at(-1)!];
    if (Math.hypot(to.x - from.x, to.y - from.y) <= width * SHORTEST) return null;
    return { kind: "arrow", color: untracked(color), width, points: [from, to], path: arrowPath(from, to, width) };
  };
  const down = (at: Spot) => {
    const using = untracked(tool);
    if (using === "erase") {
      const all = untracked(marks);
      const found = all.findLastIndex((mark) => hits(mark, at, LINE * grain()));
      if (found >= 0) commit(all.filter((_, index) => index !== found));
      return;
    }
    if (using === "text") {
      finishLabel();
      label.set({ at, size: LETTERS * grain(), text: "" });
      return;
    }
    points = [at];
    current.set(line());
  };
  const move = (at: Spot) => {
    if (points.length === 0) return;
    points.push(at);
    current.set(line());
  };
  const up = () => {
    if (points.length === 0) return;
    const made = line();
    points = [];
    current.set(null);
    if (made) commit([...untracked(marks), made]);
  };
  const drawn = (all: () => readonly Mark[]) => (canvas: CanvasRenderingContext2D) => {
    canvas.scale(1 / grain(), 1 / grain());
    for (const mark of all()) paint(canvas, mark);
  };
  const beingWritten = (): readonly Mark[] => {
    const now = label();
    const text = now?.text.trim();
    return [...(current() ? [current()!] : []), ...(now && text ? [{ kind: "text" as const, at: now.at, size: now.size, color: color(), text }] : [])];
  };

  return (
    <View class="min-h-0 flex-1 gap-3">
      <If when={!label()}>
        <Keys onTool={choose} onUndo={undo} onDone={() => void done()} />
      </If>
      <View class="flex-row flex-wrap items-center justify-center gap-1 self-center rounded-lg border border-border bg-popover p-1">
        <RadioGroup accessibilityLabel="Drawing tool" class="flex-row gap-0.5">
          <Each of={tools} key={(item) => item.tool}>
            {(item) => (
              <Radio
                checked={tool() === item().tool}
                accessibilityLabel={item().label}
                tooltip={tooltip(item().label, item().key)}
                class={cx("h-8 flex-row items-center gap-1.5 rounded-md px-2.5 hover:bg-accent", tool() === item().tool && "bg-accent", focusRing)}
                onChange={(event) => event.checked && choose(item().tool)}
              >
                <Icon name={item().icon} size="sm" />
                <Text class="text-sm text-popover-foreground">{item().label}</Text>
              </Radio>
            )}
          </Each>
        </RadioGroup>
        <RadioGroup accessibilityLabel="Color" class="flex-row px-1">
          <Each of={colors} key={(item) => item.value}>
            {(item) => (
              <Radio
                checked={color() === item().value}
                accessibilityLabel={item().label}
                tooltip={tooltip(item().label)}
                class={cx("size-8 items-center justify-center rounded-md hover:bg-accent", color() === item().value && "bg-accent", focusRing)}
                onChange={(event) => {
                  if (!event.checked) return;
                  color.set(item().value);
                  if (untracked(tool) === "erase") tool.set("pen");
                }}
              >
                <View class="size-4 rounded-full border border-border" style={{ backgroundColor: item().value }} />
              </Radio>
            )}
          </Each>
        </RadioGroup>
        <Button variant="ghost" size="sm" icon="undo-2" label="Undo" disabled={saving() || (!label() && before().length === 0)} onPress={undo} />
        <Button variant="default" size="sm" label={saving() ? "Saving…" : "Done"} disabled={saving() || natural() === null} onPress={() => void done()} />
      </View>
      <If when={problem()}>{(text) => <Text class="self-center text-sm text-white" role="alert">{text()}</Text>}</If>
      <View class="min-h-0 flex-1" onLayout={(event) => area.set({ width: event.bounds.size.width, height: event.bounds.size.height })}>
        <View class="absolute" style={place()}>
          <Image src={props.src} class="h-full w-full rounded-lg object-contain" onLoad={(event) => natural.set(event.size)} />
          <Canvas class="absolute inset-0" draw={drawn(marks)} />
          <Canvas class="absolute inset-0" draw={drawn(beingWritten)} />
          <View
            class={cx("absolute inset-0", tool() === "text" ? "cursor-text" : tool() === "erase" ? "cursor-pointer" : "cursor-crosshair")}
            role="image"
            accessibilityLabel={`Draw on ${props.name}`}
            testID="drawing"
            onStartShouldSetResponder={() => untracked(natural) !== null && !untracked(saving)}
            onResponderGrant={(event) => down(spot(event))}
            onResponderMove={(event) => move(spot(event))}
            onResponderRelease={up}
            onResponderTerminate={up}
            onResponderTerminationRequest={() => false}
          />
          <If when={label()}>
            {(now) => (
              <View class="absolute w-48 rounded-md bg-popover" style={{ left: Math.max(0, Math.min(now().at.x / grain(), place().width - 192)), top: now().at.y / grain() > place().height / 2 ? now().at.y / grain() - 40 : now().at.y / grain() + 28 }}>
                <Input
                  autoFocus
                  size="sm"
                  accessibilityLabel="Text label"
                  placeholder="Text label"
                  value={now().text}
                  onChange={(text) => label.update((was) => was && { ...was, text })}
                  onSubmit={finishLabel}
                />
              </View>
            )}
          </If>
        </View>
      </View>
    </View>
  );
}

/**
 * One attached picture or video over the whole window; the arrows go to the ones beside it.
 * `onReplace` puts the picture that was drawn on in its place.
 */
export function PictureDialog(props: { files: readonly Attachment[]; shown: string | null; onShow: (id: string | null) => void; onReplace: (id: string, file: { name: string; bytes: Uint8Array }) => Promise<void> }) {
  const drawing = signal(false);
  let dirty = false;
  const open = () => props.files.filter((file) => file.preview !== null);
  const at = () => open().findIndex((file) => file.id === props.shown);
  const file = () => open()[at()];
  const step = (by: number) =>
    untracked(() => {
      const all = open();
      if (at() >= 0 && all.length > 1) props.onShow(all[(at() + by + all.length) % all.length]!.id);
    });
  const stopDrawing = () => {
    dirty = false;
    drawing.set(false);
  };
  /** Out of the drawing first, then out of the picture. */
  const leave = async (whole: boolean) => {
    if (dirty && !(await confirm({ title: "Discard your drawing?", description: "The picture stays as it was.", confirmLabel: "Discard", destructive: true }))) return;
    stopDrawing();
    if (whole) props.onShow(null);
  };
  const save = async (bytes: Uint8Array | null) => {
    const now = untracked(file);
    if (bytes && now) await props.onReplace(now.id, { name: pngName(now.name), bytes });
    stopDrawing();
    if (bytes) props.onShow(null);
  };
  return (
    <Base
      open={file() !== undefined}
      onOpenChange={(event) => {
        if (!event.open) void leave(true);
      }}
      animation="fade"
      // A dialog that closes does not ask first.
      closeOnEscape={!drawing()}
      closeOnBackdropPress={!drawing()}
      accessibilityLabel={file()?.name ?? "Picture"}
      backdropClass="bg-black/75"
      class="m-auto h-[92%] w-[92%] gap-2"
      testID="picture"
    >
      <View class="min-h-8 flex-row items-center gap-2 px-12">
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-white/90" accessibilityLiveRegion="polite">
          {file() ? `${file()!.name}${open().length > 1 ? ` (${at() + 1}/${open().length})` : ""}` : ""}
        </Text>
        <If when={file()?.kind === "image" && !drawing()}>
          <Press icon="pencil" label="Draw on the picture" onPress={() => drawing.set(true)} />
        </If>
        <Press icon="x" label="Close" onPress={() => void leave(true)} />
      </View>
      <Each of={file() ? [file()!] : []} key={(shown) => shown.id}>
        {(shown) => (
          <If
            when={drawing()}
            else={
              <View class="min-h-0 flex-1 flex-row items-center gap-2">
                <View class="w-10 items-center">
                  <If when={open().length > 1}><Press icon="chevron-left" label="Previous" onPress={() => step(-1)} /></If>
                </View>
                <View class="h-full min-w-0 flex-1 items-center justify-center">
                  <If when={shown().kind === "image"} else={<Video src={shown().preview!} controls class="h-full w-full object-contain" />}>
                    <Zoomable src={shown().preview!} name={shown().name} onError={() => {}} onStep={step} />
                  </If>
                </View>
                <View class="w-10 items-center">
                  <If when={open().length > 1}><Press icon="chevron-right" label="Next" onPress={() => step(1)} /></If>
                </View>
              </View>
            }
          >
            <Drawing src={shown().preview!} name={shown().name} onDirty={(on) => (dirty = on)} onLeave={() => void leave(false)} onDone={save} />
          </If>
        )}
      </Each>
    </Base>
  );
}
