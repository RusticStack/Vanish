// A comparison kept in Rust, as signals.
import { cleanup, computed, effect, signal, untracked, type Accessor } from "nsh";
import { focusedWindow } from "nsh/desktop";
import { Comparison, type ComparisonInput, type ComparisonState } from "vanish-native";

export interface Shown {
  key: string;
  rust: Comparison;
  state: Accessor<ComparisonState>;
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
    const state = signal(rust.state());
    rust.onChange(() => state.set(rust.state()));
    void rust.run();
    shown = { key, rust, state, offset: 0 };
  }
  held.set(key, shown);
  shown.rust.watch(true);
  return shown;
}

function rest(shown: Shown) {
  shown.rust.watch(false);
  while (held.size > HELD) {
    const [key, oldest] = held.entries().next().value!;
    held.delete(key);
    oldest.rust.dispose();
  }
}

/** The comparison `input` asks for, another one whenever that changes. */
export function comparing(input: Accessor<ComparisonInput | null>): Accessor<Shown | null> {
  const shown = signal<Shown | null>(null);
  // How it starts is no part of what it is.
  const key = computed(() => {
    const of = input();
    return of ? JSON.stringify({ ...of, open: undefined, hideTests: undefined }) : "";
  });
  effect(() => {
    const now = key();
    const of = untracked(input);
    if (!now || !of) return shown.set(null);
    const next = take(now, of);
    shown.set(next);
    // Coming back to the window reads again what is old by now.
    effect(() => {
      if (focusedWindow()) next.rust.watch(true);
    });
    cleanup(() => rest(next));
  });
  return shown;
}
