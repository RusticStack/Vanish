// Development only: every control, and the pattern of the Rust binding.
import { appInfo, List, resource, Text, View } from "nsh";
import { Diagnostics } from "vanish-native";
import { Button, ScrollArea } from "../ui";
import { Gallery } from "../ui/gallery";

/** A changing list from Rust in a `List`: `recent` is an accessor Rust writes to. */
function NativeLog() {
  const recent = resource(() => Diagnostics.recent());
  return (
    <View class="h-48 gap-2 border-t border-border p-5">
      <View class="flex-row items-center gap-3">
        <Text class="flex-1 text-sm font-semibold text-foreground" role="header">
          Rust binding: the local log
        </Text>
        <Button size="sm" variant="outline" label="Add a line" onPress={() => Diagnostics.note("a line from the gallery")} />
      </View>
      <List each={recent()?.().lines ?? []} keyExtractor={(line, index) => `${index} ${line}`} class="flex-1" initialScrollAtEnd>
        {(line) => <Text class="truncate font-mono text-xs text-muted-foreground">{line()}</Text>}
      </List>
    </View>
  );
}

export function GalleryPage() {
  return appInfo().development ? (
    <View class="min-h-0 flex-1">
      <Gallery />
      <NativeLog />
    </View>
  ) : (
    <ScrollArea>
      <Text class="p-5 text-sm text-muted-foreground">The gallery is part of development builds.</Text>
    </ScrollArea>
  );
}
