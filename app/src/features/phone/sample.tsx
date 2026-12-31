import { signal, Text, View } from "nsh";
import { Live } from "vanish-native";
import { Button, toast } from "../../ui";

// Each activity gets its own copy of the app, fixed for the lifetime of the screen.
export const inSample = Live.inSample();

export function SampleButton() {
  const busy = signal(false);
  const change = async () => {
    if (busy()) return;
    busy.set(true);
    try {
      await Live.toggleSample();
    } catch {
      toast({ type: "error", title: inSample ? "Could not exit the sample. Use Back to return." : "Could not open the sample workspace" });
    } finally {
      busy.set(false);
    }
  };
  return <Button variant={inSample ? "ghost" : "outline"} label={inSample ? "Exit sample" : "Try a sample workspace"} loading={busy()} onPress={() => void change()} />;
}

export function SampleBar() {
  if (!inSample) return null;
  return (
    <View class="flex-row items-center gap-2 bg-primary/10 pl-5 pr-2">
      <Text class="min-w-0 flex-1 text-sm font-medium text-foreground">Offline sample</Text>
      <SampleButton />
    </View>
  );
}
