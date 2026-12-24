// A font file, drawn in its own letters.
import { registerFont, Scroll, signal, Text, View, type JSX } from "nsh";
import { Files } from "vanish-native";
import type { Document } from "./documents";
import { LoadingFile } from "./notices";

const SIZES = [12, 16, 24, 40, 64];
const PANGRAM = "The quick brown fox jumps over the lazy dog.";

export function FontView(props: { document: Document; damaged: JSX.Element }) {
  const { server, folder, path } = props.document;
  const family = signal<string | null>(null);
  const failed = signal(false);
  const load = async () => {
    try {
      family.set((await registerFont(await Files.url(server, folder, path))).family);
    } catch {
      failed.set(true);
    }
  };
  void load();
  return (
    <If when={!failed()} else={props.damaged}>
      <If when={family()} else={<LoadingFile />}>
        {(name) => (
          <Scroll class="min-h-0 flex-1" contentClass="gap-6 p-8">
            <Text class="text-foreground" style={{ fontFamily: name(), fontSize: 40 }} role="header">
              Font preview
            </Text>
            <Each of={SIZES} key={(size) => size}>
              {(size) => (
                <View class="gap-2">
                  <Text class="font-mono text-xs text-muted-foreground">{`${size()} px`}</Text>
                  <Text class="text-foreground" style={{ fontFamily: name(), fontSize: size(), lineHeight: size() * 1.4 }}>
                    {PANGRAM}
                  </Text>
                </View>
              )}
            </Each>
          </Scroll>
        )}
      </If>
    </If>
  );
}
