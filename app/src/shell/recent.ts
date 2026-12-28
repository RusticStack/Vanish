/** Keep the last `limit` values set, and find older ones while somebody else holds them. */
export function recent<T extends object>(limit: number) {
  const held = new Map<string, T>();
  const older = new Map<string, WeakRef<T>>();
  const released = new FinalizationRegistry<string>((key) => {
    // The key may have been used again before this ran.
    if (!older.get(key)?.deref()) older.delete(key);
  });

  const retire = (key: string) => {
    if (!held.has(key)) return;
    if (older.has(key)) {
      held.delete(key);
      return;
    }
    // QuickJS can release the last reference at delete. Only index survivors.
    const weak = new WeakRef(held.get(key)!);
    held.delete(key);
    const value = weak.deref();
    if (value) {
      older.set(key, weak);
      released.register(value, key);
    }
  };

  return {
    get: (key: string) => held.get(key) ?? older.get(key)?.deref(),
    set(key: string, value: T) {
      const old = older.get(key);
      if (old && old.deref() !== value) older.delete(key);
      held.delete(key);
      held.set(key, value);
      if (held.size > limit) retire(held.keys().next().value!);
    },
    retire,
  };
}
