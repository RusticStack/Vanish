// The state of an instance that lives in Rust.
import { signal, type Accessor } from "nsh";

/** What `read` gives, read again when the instance says that it changed. `end` disposes the instance: a call that is on its way by then still arrives, and is left out. */
export function follow<T>(rust: { onChange(hear: () => void): unknown; dispose(): void }, read: () => T, heard?: () => void): { state: Accessor<T>; end: () => void } {
  const state = signal(read());
  let over = false;
  rust.onChange(() => {
    if (over) return;
    state.set(read());
    heard?.();
  });
  return {
    state,
    end() {
      over = true;
      rust.dispose();
    },
  };
}
