// The first start on a phone: which computer, and whether to hear from it later.
import { signal, Text, View } from "nsh";
import { Computers } from "vanish-native";
import { openPrivacyPolicy } from "../../shell/api";
import { Brand } from "../../shell/brand/Brand";
import { Button, ScrollArea, toast } from "../../ui";
import { ComputerForm, type Reached } from "./form";
import { AskNotices } from "./notices";
import { SampleButton } from "./sample";

export function Welcome(props: { onDone: () => void }) {
  const added = signal<string | null>(null);
  const save = (found: Reached) => {
    try {
      Computers.add(found.host, found.port, found.name, found.environmentId);
      added.set(found.name);
    } catch (error) {
      toast({ type: "error", title: "Could not save this computer", description: error instanceof Error ? error.message : String(error) });
    }
  };
  return (
    <View class="flex-1 bg-background pb-[env(safe-area-inset-bottom)] pt-[env(safe-area-inset-top)]">
      <If
        when={added()}
        else={
          <ScrollArea contentClass="gap-8 px-6 pb-10 pt-16">
            <Brand />
            <View class="gap-3">
              <Text class="text-3xl font-semibold tracking-tight text-foreground" role="header">Which computer runs your agents?</Text>
              <Text class="text-base text-muted-foreground">Vanish on this phone shows the chats of your computer. Both need Tailscale with the same account.</Text>
            </View>
            <View class="gap-3">
              <ComputerForm submitLabel="Connect" onReached={save} />
              <SampleButton />
              <Button variant="ghost-muted" size="sm" label="Privacy policy" onPress={() => void openPrivacyPolicy()} />
            </View>
          </ScrollArea>
        }
      >
        {(computer) => <AskNotices computer={computer()} onDone={props.onDone} />}
      </If>
    </View>
  );
}
