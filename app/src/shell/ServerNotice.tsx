// Said over the main area: this computer's server cannot be started, or a server runs another version.
import { signal, Text, View, type JSX } from "nsh";
import { Diagnostics } from "vanish-native";
import { Button, Icon } from "../ui";
import { client, localKey } from "./client";
import { attempt } from "./live";
import { isUpdating, whileUpdating } from "./server-update";

function Notice(props: { title: string; text: string; urgent?: boolean; children?: JSX.Element }) {
  return (
    <View class="mx-5 mb-2 flex-row items-center gap-3 rounded-lg border border-border bg-card px-3 py-2" role={props.urgent ? "alert" : "status"}>
      <Icon name="triangle-alert" tone={props.urgent ? "destructive" : "warning"} />
      <View class="min-w-0 flex-1">
        <Text class="text-sm font-medium text-foreground">{props.title}</Text>
        <Text class="text-sm text-muted-foreground">{props.text}</Text>
      </View>
      {props.children}
    </View>
  );
}

/** The versions the user has read about, by server. They are told again after the next start. */
const read = signal<ReadonlySet<string>>(new Set());

export function ServerNotice() {
  const local = localKey();
  const failed = () => client().localServer().state === "failed";
  const others = () =>
    client()
      .connections()
      .filter((one) => one.connected && one.otherVersion && !read().has(`${one.server}/${one.otherVersion}`));
  return (
    <>
      <If when={failed()}>
        <Notice urgent title="Vanish could not start on this computer" text={client().localServer().error ?? ""}>
          <Button variant="outline" size="compact" label="Open log" onPress={() => Diagnostics.openLog()} />
          <Button size="compact" label="Try again" onPress={() => client().retryLocalServer()} />
        </Notice>
      </If>
      <Each of={others()} key={(one) => one.server}>
        {(one) => (
          <Notice
            title={one().server === local ? "Vanish was updated" : `${one().label} runs another version of Vanish`}
            text={
              one().server === local
                ? `The server on this computer still runs version ${one().otherVersion}. The new one takes over as soon as no agent works.`
                : isUpdating(one().server)
                  ? "The new version is on its way there. It takes over as soon as no agent works."
                  : `Version ${one().otherVersion} is there. Something may not work until both have the same version.`
            }
          >
            <If when={one().canUpdate}>
              <Button size="compact" label="Update" loading={isUpdating(one().server)} accessibilityLabel={`Update Vanish on ${one().label}`} onPress={() => void attempt("Could not update Vanish there", whileUpdating(one().server, () => client().updateServer(one().server)))} />
            </If>
            <Button variant="outline" size="compact" label="Dismiss" onPress={() => read.set(new Set(read()).add(`${one().server}/${one().otherVersion}`))} />
          </Notice>
        )}
      </Each>
    </>
  );
}
