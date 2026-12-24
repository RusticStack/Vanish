// An agent's MCP server needs a sign-in: a card when the agent asked for it, else words after its notice.
import { signal, Text, View } from "nsh";
import type { ChatSignIn } from "vanish-native";
import { attempt } from "../../shell/api";
import { Button, Icon } from "../../ui";
import { SignInDialog } from "../settings/tools/sign-in";
import { TextButton } from "./parts";
import type { ChatView } from "./view";

/** Whether it is done, which the notice itself never says. */
const stateOf = (view: ChatView, line: string) => view.kept<"" | "signedIn" | "off" | "quiet">(`sign-in:${line}`, "");

function Dialog(props: { view: ChatView; signIn: ChatSignIn; onDone: () => void; onClose: () => void }) {
  const { server, place } = props.signIn;
  const { feed } = props.view;
  return <SignInDialog name={server} steps={{ start: () => feed.signIn(server, place), finish: (address) => feed.finishSignIn(server, place, address) }} onDone={props.onDone} onClose={props.onClose} />;
}

export function SignInCard(props: { view: ChatView; line: string; signIn: ChatSignIn }) {
  const open = signal(false);
  const state = () => stateOf(props.view, props.line);
  const name = () => props.signIn.server;
  return (
    <>
      <If
        when={state()() === "signedIn"}
        else={
          <View class="my-1 w-full gap-3 rounded-xl border border-border/60 bg-card p-4">
            <View class="flex-row items-center gap-3">
              <View class="size-9 items-center justify-center rounded-lg border border-border/60 bg-background">
                <Icon name="plug" size="lg" />
              </View>
              <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{`Sign in to ${name()}`}</Text>
              <Button size="xs" label="Sign in" accessibilityLabel={`Sign in to ${name()}`} onPress={() => open.set(true)} />
            </View>
            <Text class="text-sm text-muted-foreground">The agent needs this sign-in to use the server. You'll finish it in your browser.</Text>
          </View>
        }
      >
        <View class="min-h-6 w-full select-none flex-row items-center gap-1.5 px-0.5 py-0.5">
          <Icon name="plug" />
          <Text class="min-w-0 shrink truncate text-sm text-muted-foreground">{`Signed in to ${name()}`}</Text>
          <Icon name="check" size="sm" class="tint-success-foreground" />
        </View>
      </If>
      <If when={open()}>
        <Dialog view={props.view} signIn={props.signIn} onDone={() => state().set("signedIn")} onClose={() => open.set(false)} />
      </If>
    </>
  );
}

export function SignInActions(props: { view: ChatView; line: string; signIn: ChatSignIn }) {
  const open = signal(false);
  const state = () => stateOf(props.view, props.line);
  const name = () => props.signIn.server;
  // Read again when something was done here.
  const other = () => (state()(), props.view.feed.withoutSignIn(name()));
  const skip = async () => {
    const off = other() === "turnOff";
    const done = await attempt(off ? "Could not turn the server off" : "Could not save the setting", props.view.feed.skipSignIn(name()));
    if (done) state().set(off ? "off" : "quiet");
  };
  return (
    <>
      <If
        when={state()() === "signedIn"}
        else={
          <If
            when={state()() === "off" || other() === "isOff"}
            else={
              <View class="shrink-0 flex-row items-center gap-2">
                <TextButton class="text-sm" tone="foreground" label="Sign in" hint={`Sign in to ${name()}`} onPress={() => open.set(true)} />
                <If when={other() === "turnOff"}>
                  <TextButton class="text-sm" label="Turn off" hint={`Turn off ${name()} for agents in Vanish`} onPress={() => void skip()} />
                </If>
                <If when={other() === "doNotAsk" && state()() !== "quiet"}>
                  <TextButton class="text-sm" label="Don't ask again" hint={`Don't ask to sign in to ${name()} again`} onPress={() => void skip()} />
                </If>
              </View>
            }
          >
            <Text class="shrink-0 text-sm text-muted-foreground">Turned off</Text>
          </If>
        }
      >
        <Text class="shrink-0 text-sm text-success-foreground">Signed in</Text>
      </If>
      <If when={open()}>
        <Dialog view={props.view} signIn={props.signIn} onDone={() => state().set("signedIn")} onClose={() => open.set(false)} />
      </If>
    </>
  );
}
