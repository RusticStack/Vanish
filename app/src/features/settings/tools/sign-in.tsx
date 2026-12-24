// Signing in to an MCP server: approve in the browser, then paste the address it lands on, which
// is often a page of another computer that does not load.
import { cleanup, signal, Text, View } from "nsh";
import { toast, Button, Dialog, Field, Input } from "../../../ui";
import { openWebPage, useCopy } from "../accounts/parts";
import { errorText } from "../asked";
import { settingsData } from "../source";

export interface SignInTarget {
  server: string;
  project: string | null;
  name: string;
  /** The chat whose agent asks for the sign-in; Vanish itself signs in without one. */
  chat: string | null;
}

/** How a sign-in is started and ended. */
export interface SignInSteps {
  /** Gives the page to approve it on, null when it is done already. */
  start(): Promise<string | null>;
  finish(address: string): Promise<void>;
}

export function McpSignIn(props: { target: SignInTarget; onClose: () => void }) {
  const { server, project, name, chat } = props.target;
  const steps: SignInSteps = {
    start: () => settingsData().Mcp.signIn(server, project, name, chat),
    finish: (address) => settingsData().Mcp.finishSignIn(server, project, name, chat, address),
  };
  return <SignInDialog name={name} steps={steps} onClose={props.onClose} />;
}

export function SignInDialog(props: { name: string; steps: SignInSteps; onDone?: () => void; onClose: () => void }) {
  const { name, steps } = props;
  const url = signal<string | null>(null);
  const address = signal("");
  const busy = signal(true);
  const failure = signal<string | null>(null);
  const { copied, copy } = useCopy();
  let here = true;
  cleanup(() => {
    here = false;
  });
  const done = () => {
    toast({ type: "success", title: `Signed in to ${name}` });
    props.onDone?.();
    props.onClose();
  };
  const step = async (work: () => Promise<void>) => {
    busy.set(true);
    failure.set(null);
    try {
      await work();
    } catch (error) {
      if (here) failure.set(errorText(error));
    }
    if (here) busy.set(false);
  };
  const begin = () =>
    step(async () => {
      const page = await steps.start();
      if (!here) return;
      if (page === null) done();
      else url.set(page);
    });
  const finish = () => {
    if (busy() || !address().trim()) return;
    void step(async () => {
      await steps.finish(address().trim());
      if (here) done();
    });
  };
  void begin();
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={`Sign in to ${name}`}
      description="Approve access in your browser. It then opens a page that may not load: copy the address of that page and paste it here."
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          {url() === null && failure() !== null ? (
            <Button label="Try again" onPress={() => void begin()} />
          ) : (
            <Button label="Finish sign-in" loading={url() !== null && busy()} disabled={url() === null || !address().trim()} onPress={finish} />
          )}
        </>
      }
    >
      <If when={url()} else={failure() === null ? <Text class="text-sm text-muted-foreground">Starting the sign-in…</Text> : <View />}>
        {(page) => (
          <View class="gap-4">
            <View class="flex-row flex-wrap gap-2">
              <Button size="sm" variant="outline" icon="external-link" label="Open sign-in page" onPress={() => void openWebPage(page())} />
              <Button size="sm" variant="ghost" icon={copied() ? "check" : "copy"} label={copied() ? "Copied" : "Copy link"} onPress={() => copy(page())} />
            </View>
            <Field label="Address of the page your browser opened">
              <Input accessibilityLabel="Address of the page your browser opened" value={address()} onChange={address.set} onSubmit={finish} />
            </Field>
          </View>
        )}
      </If>
      <If when={failure()}><Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{failure()}</Text></If>
    </Dialog>
  );
}
