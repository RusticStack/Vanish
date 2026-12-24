// The parts of the card in the user's order, each with a grip that moves it.
import { effect, keymap, signal, Text, untracked, View, type JSX } from "nsh";
import { cx, focusRing, Icon, popupSurface } from "../../ui";
import { blockOrder, blocks, moveBlock, type BlockId } from "./state";

const infoOf = (id: BlockId) => blocks.find((block) => block.id === id)!;
interface Held {
  block: BlockId;
}
const isHeld = (value: unknown): value is Held => typeof value === "object" && value !== null && "block" in value;

function Grip(props: { id: BlockId; /** The blocks one sees, in their order. */ shown: () => BlockId[] }) {
  const focused = signal(false);
  const step = (by: number) => {
    const shown = props.shown();
    const target = shown[shown.indexOf(props.id) + by];
    if (target) moveBlock(props.id, target);
  };
  effect(() => {
    if (!focused()) return;
    return keymap.bind({ up: () => step(-1), down: () => step(1) }, { when: "always", overFocused: true, repeat: true });
  });
  return (
    <View
      class={cx("absolute -left-2 top-0 h-8 w-2 items-center justify-center rounded-sm opacity-0 group-hover:opacity-100 focus-visible:opacity-100", focusRing)}
      style={{ cursor: "grab" }}
      focusable
      accessible
      role="button"
      accessibilityLabel={`Move ${infoOf(props.id).label}`}
      accessibilityHint="Drag, or use the up and down arrow keys."
      accessibilityValue={{ text: `${props.shown().indexOf(props.id) + 1} of ${props.shown().length}` }}
      onFocus={() => focused.set(true)}
      onBlur={() => focused.set(false)}
      dragValue={{ block: props.id }}
      dragPreview={
        <View class={cx(popupSurface, "h-8 flex-row items-center gap-1 px-2")}>
          <Icon name="grip-vertical" size="xs" />
          <Text class="text-sm text-popover-foreground">{infoOf(props.id).label}</Text>
        </View>
      }
    >
      <Icon name="grip-vertical" size="xs" />
    </View>
  );
}

/** Draws what `render` has for each block. A block without content takes no room, no line and no grip. */
export function Blocks(props: { render: Record<BlockId, () => JSX.Element> }) {
  const filled = signal<ReadonlySet<BlockId>>(new Set<BlockId>());
  const target = signal<{ over: BlockId; below: boolean } | null>(null);
  const shown = () => blockOrder().filter((id) => filled().has(id));
  const note = (id: BlockId, isFilled: boolean) => {
    if (untracked(filled).has(id) === isFilled) return;
    filled.update((now) => new Set(isFilled ? [...now, id] : [...now].filter((other) => other !== id)));
  };
  /** The block one sees above this one; null for the first and for an empty one. */
  const above = (id: BlockId) => {
    const order = shown();
    const at = order.indexOf(id);
    return at > 0 ? order[at - 1]! : null;
  };
  return (
    <Each of={blockOrder()} key={(id) => id}>
      {(each) => {
        const id = untracked(each);
        return (
          <View
            // As wide as the card: the grips stand in its edge, and one that is drawn along there has to land.
            class="group -mx-2 px-2"
            canDrop={(value: unknown) => isHeld(value) && value.block !== id}
            onDragOver={({ value }) => {
              if (!isHeld(value)) return;
              const order = untracked(blockOrder);
              target.set({ over: id, below: order.indexOf(value.block) < order.indexOf(id) });
            }}
            onDragLeave={() => untracked(target)?.over === id && target.set(null)}
            onDrop={({ value }) => {
              target.set(null);
              if (isHeld(value)) moveBlock(value.block, id);
            }}
          >
            <If when={above(id)}>{(other) => <View class={infoOf(other()).group === infoOf(id).group ? "h-0.5" : "-mx-2 my-1 h-px bg-border"} />}</If>
            <View>
              <View class="gap-0.5" onLayout={(event) => note(id, event.bounds.size.height > 0)}>
                {props.render[id]()}
              </View>
              <If when={filled().has(id)}>
                <Grip id={id} shown={shown} />
              </If>
              <If when={target()?.over === id ? target() : null}>
                {(at) => <View class={cx("absolute inset-x-0 h-0.5 rounded-full bg-primary", at().below ? "-bottom-px" : "-top-px")} />}
              </If>
            </View>
          </View>
        );
      }}
    </Each>
  );
}
