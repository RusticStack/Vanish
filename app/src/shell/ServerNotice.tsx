// Said over the main area while this computer's server cannot be started.
import { Text, View } from "nsh";
import { Diagnostics } from "vanish-native";
import { Button, Icon } from "../ui";
import { client } from "./client";

export function ServerNotice() {
  const failed = () => client().localServer().state === "failed";
  return (
    <If when={failed()}>
      <View class="mx-5 mb-2 flex-row items-center gap-3 rounded-lg border border-border bg-card px-3 py-2" role="alert">
        <Icon name="triangle-alert" tone="destructive" />
        <View class="min-w-0 flex-1">
          <Text class="text-sm font-medium text-foreground">Vanish could not start on this computer</Text>
          <Text class="text-sm text-muted-foreground">{client().localServer().error ?? ""}</Text>
        </View>
        <Button variant="outline" size="compact" label="Open log" onPress={() => Diagnostics.openLog()} />
        <Button size="compact" label="Try again" onPress={() => client().retryLocalServer()} />
      </View>
    </If>
  );
}
