// The state of an instance that lives in Rust.
import { signal, type Accessor } from "nsh";

export interface InstanceState<T> {
  state: Accessor<T>;
  /** Disposes the instance. */
  end: () => void;
}

/** What `read` gives, read again each time the instance says that it changed: a value that comes along may be older than the state. */
export function instanceState<T>(rust: { onChange(hear: () => void): unknown; dispose(): void }, read: () => T, changed?: () => void): InstanceState<T> {
  const state = signal(read());
  let over = false;
  rust.onChange(() => {
    // Still arrives when it was on its way as the instance ended.
    if (over) return;
    state.set(read());
    changed?.();
  });
  return {
    state,
    end() {
      over = true;
      rust.dispose();
    },
  };
}
