// Entry for `shell/live.test.ts`: a `liveList` whose Rust side is played by buttons.
import { List, mount, signal, Text, View } from "nsh";
import type { ListChange } from "vanish-native";
import { liveList } from "../shell/live";
import { Button } from "../ui";

const names = new Map(Array.from({ length: 2000 }, (_, i) => [`k${i}`, `Row ${i}`]));
let listener: (change: ListChange) => void = () => {};
const reads = signal(0);
const preview = signal(false);
let count = 0;

const list = liveList({
  keys: () => [...names.keys()],
  row: (key) => {
    count += 1;
    const name = names.get(key);
    return name === undefined ? null : { name };
  },
  onChange: (next) => {
    listener = next;
    return () => {};
  },
});

const post = (change: Partial<ListChange>) => listener({ splices: [], changed: [], ...change });

const steps = {
  Rename: () => {
    names.set("k3", "Renamed");
    post({ changed: ["k3"] });
  },
  Insert: () => {
    names.set("new", "New row");
    post({ splices: [{ at: 0, removed: 0, keys: ["new"] }] });
  },
  "Move row 5 up": () => post({ splices: [{ at: 6, removed: 1, keys: [] }, { at: 0, removed: 0, keys: ["k5"] }] }),
  "Keep two": () => {
    for (const key of [...names.keys()]) if (key !== "k0" && key !== "k1") names.delete(key);
    post({ splices: [{ at: 0, removed: 2001, keys: ["k0", "k1"] }] });
  },
  "Lose the last": () => names.delete("k1999"),
  "Tell it": () => post({ splices: [{ at: 1999, removed: 1, keys: [] }] }),
  Clear: () => {
    names.clear();
    post({ splices: [{ at: 0, removed: 2, keys: [] }] });
  },
  "Bring back": () => {
    names.set("k0", "Back again");
    post({ splices: [{ at: 0, removed: 0, keys: ["k0"] }] });
  },
  Count: () => reads.set(count),
};

const cache = {
  Preview: () => preview.update((open) => !open),
  "Read preview": () => list.find("k900"),
  Browse: () => {
    for (let i = 1000; i < 2000; i++) list.find(`k${i}`);
  },
  Stream: () => {
    for (let i = 0; i < 600; i++) {
      names.set("k1999", `Update ${i}`);
      post({ changed: ["k1999"] });
      list.find("k1999");
    }
  },
  "Read neighbor": () => list.find("k1998"),
  "Lose row 3": () => {
    names.delete("k3");
    post({ changed: ["k3"] });
  },
};

mount(() => (
  <View class="flex-1 bg-background">
    <View class="flex-row gap-1">
      {Object.entries(steps).map(([label, run]) => (
        <Button label={label} onPress={run} />
      ))}
    </View>
    <View class="flex-row gap-1">
      {Object.entries(cache).map(([label, run]) => (
        <Button label={label} onPress={run} />
      ))}
      <If when={preview()}>
        <Text class="text-foreground">{`Preview ${list.find("k900")?.name}`}</Text>
      </If>
      <Text class="text-foreground">{list.find("k3") ? "Found" : "Missing"}</Text>
    </View>
    <Text class="text-foreground">{`${reads()} reads`}</Text>
    <List each={list.keys()} class="flex-1">
      {(key) => <If when={list.row(key())}>{(row) => <Text class="h-6 text-foreground">{row().name}</Text>}</If>}
    </List>
  </View>
));
