// Registrations that follow the window in front: a popped-out chat has its own composer,
// and its commands and facts must not stand in for the main window's.
import { cleanup, signal, untracked } from "nsh";
import { currentWindow, focusedWindow } from "nsh/desktop";

interface Entry<T> {
  window: string;
  value: T;
  live?: () => boolean;
}

export function scopedRegistry<T>() {
  const stacks = new Map<string, Entry<T>[]>();
  const version = signal(0);
  const changed = () => version.set(untracked(version) + 1);
  const newest = (name: string, window: string | undefined) => stacks.get(name)?.findLast((entry) => entry.window === window && (entry.live?.() ?? true));
  return {
    /** Adds until the returned function runs or the adding component goes away. While `live`
     *  says no, an older entry of the window stands in. */
    add(items: readonly (readonly [string, T])[], live?: () => boolean) {
      const window = currentWindow().id;
      const added = items.map(([name, value]) => [name, { window, value, live }] as const);
      for (const [name, entry] of added) {
        const stack = stacks.get(name);
        if (stack) stack.push(entry);
        else stacks.set(name, [entry]);
      }
      changed();
      let present = true;
      const remove = () => {
        if (!present) return;
        present = false;
        for (const [name, entry] of added) {
          const stack = stacks.get(name)!;
          stack.splice(stack.indexOf(entry), 1);
          if (stack.length === 0) stacks.delete(name);
        }
        changed();
      };
      cleanup(remove);
      return remove;
    },
    /** The newest of a name from the focused window, else from the main one. Reactive. */
    pick(name: string): T | undefined {
      version();
      const stack = stacks.get(name);
      if (!stack) return undefined;
      return (newest(name, focusedWindow()?.id) ?? newest(name, "main") ?? stack.at(-1))?.value;
    },
    /** The newest of a name from the focused window alone. Reactive. */
    own(name: string): T | undefined {
      version();
      return newest(name, focusedWindow()?.id ?? "main")?.value;
    },
    /** Every name, in the order first added. Reactive. */
    names(): string[] {
      version();
      return [...stacks.keys()];
    },
  };
}
