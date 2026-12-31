// A comparison kept in Rust, as signals.
import { cleanup, computed, effect, untracked, type Accessor } from "nsh";
import { focusedWindow } from "nsh/desktop";
import { Comparison, type ComparisonInput, type ComparisonState } from "vanish-native";
import { instanceState, type InstanceState } from "../../shell/instance";

export interface Shown extends InstanceState<ComparisonState> {
  key: string;
  rust: Comparison;
  viewers: number;
  /** How far it is scrolled. */
  offset: number;
}

// The panel goes with its tab. The comparisons looked at last stay, so that coming back shows
// them at once, with their folds, at their place.
const HELD = 4;
const held = new Map<string, Shown>();

function take(key: string, input: ComparisonInput): Shown {
  let shown = held.get(key);
  if (shown) held.delete(key);
  else {
    const rust = new Comparison(input);
    shown = { key, rust, ...instanceState(rust, () => rust.state()), offset: 0, viewers: 0 };
    void rust.run();
  }
  held.set(key, shown);
  return shown;
}

function rest(shown: Shown) {
  if (--shown.viewers > 0) return;
  shown.rust.watch(false);
  for (const [key, oldest] of held) {
    if (held.size <= HELD) break;
    if (oldest.viewers > 0) continue;
    held.delete(key);
    oldest.end();
  }
}

/** The comparison `input` asks for, another one whenever that changes. */
export function comparing(input: Accessor<ComparisonInput | null>): Accessor<Shown | null> {
  // How it starts is no part of what it is.
  const key = computed(() => {
    const of = input();
    return of ? JSON.stringify({ ...of, open: undefined, hideTests: undefined }) : "";
  });
  const shown = computed(() => {
    const now = key();
    return untracked(() => (now && input() ? take(now, input()!) : null));
  });
  effect(() => {
    const next = shown();
    if (!next) return;
    next.viewers++;
    next.rust.watch(true);
    // Coming back to the window reads again what is old by now.
    effect(() => {
      if (focusedWindow()) next.rust.watch(true);
    });
    cleanup(() => rest(next));
  });
  return shown;
}
