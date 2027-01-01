// The vendor's own sign-in, shown as its program runs it: a page in the browser, a code to enter
// there or to bring back, or a key.
import { computed, effect, signal, Text, untracked, View } from "nsh";
import { confirm } from "../../../shell/api";
import { Button, Field, Icon, Input, Select, SettingsRow, Spinner } from "../../../ui";
import type { Account, AuthInteraction, AuthState } from "./data";
import { attempt, openWebPage, useCopy } from "./parts";
import { accountsData } from "./source";
import { isSigningIn, maskEmail, programNames, usesCliProfile } from "./words";

/** An address that shows in full only after a press, so that a shared screen does not give it away. */
export function Email(props: { email: string }) {
  const shown = signal(false);
  return (
    <Button
      variant="link"
      size="xs"
      class="px-0"
      label={shown() ? props.email : maskEmail(props.email)}
      accessibilityLabel={shown() ? props.email : "Show the e-mail address"}
      hint={shown() ? "Hide the address" : "Show the address"}
      onPress={() => shown.set(!shown())}
    />
  );
}

function Answer(props: { label: string; help: string; onSubmit: (text: string) => void }) {
  const text = signal("");
  const tried = signal(false);
  const submit = () => {
    const value = text().trim();
    tried.set(true);
    if (value) props.onSubmit(value);
  };
  return (
    <Field label={props.label} help={props.help} error={tried() && !text().trim() ? "Paste it here first." : undefined}>
      <View class="flex-row gap-2">
        <Input class="min-w-0 flex-1" accessibilityLabel={props.label} value={text()} onChange={text.set} onSubmit={submit} invalid={tried() && !text().trim()} />
        <Button label="Continue" onPress={submit} />
      </View>
    </Field>
  );
}

function VendorPage(props: { program: string; url: string }) {
  return (
    <>
      <Text class="text-sm text-muted-foreground">{`${props.program} opens its own sign-in page. Sign in there, then come back.`}</Text>
      <LinkButtons url={props.url} />
    </>
  );
}

function LinkButtons(props: { url: string }) {
  const { copied, copy } = useCopy();
  return (
    <View class="flex-row flex-wrap gap-2">
      <Button size="sm" icon="external-link" label="Open browser" onPress={() => void openWebPage(props.url)} />
      <Button size="sm" variant="outline" icon={copied() ? "check" : "copy"} label={copied() ? "Copied" : "Copy link"} onPress={() => copy(props.url)} />
    </View>
  );
}

function Step(props: { interaction: AuthInteraction; program: string; onPasted: (text: string) => void; onAnswer: (values: Record<string, string>) => void }) {
  const at = () => props.interaction;
  // The program sends its state again and again: a branch is built anew only when its kind changes, so that what is typed stays.
  const kind = computed(() => props.interaction.type);
  const takesCode = computed(() => props.interaction.type === "browser" && props.interaction.takesCode);
  const fields = () => (props.interaction.type === "credentials" ? props.interaction : null);
  const values = signal<Record<string, string>>({});
  const code = useCopy();
  return (
    <View class="gap-3">
      {kind() === "browser" ? (
        <>
          <VendorPage program={props.program} url={(at() as { url: string }).url} />
          {takesCode() ? <Answer label="Code" help="The page shows a code at the end. Paste it here." onSubmit={props.onPasted} /> : null}
        </>
      ) : null}
      {kind() === "deviceCode" ? (
        <>
          <Text class="text-sm text-muted-foreground">Open the page and enter this code there.</Text>
          <View class="flex-row items-center gap-2 self-start rounded-lg border border-border bg-code py-1 pl-3 pr-1">
            <Text class="font-mono text-base font-medium text-foreground">{(at() as { userCode: string }).userCode}</Text>
            <Button variant="ghost-muted" size="icon-sm" icon={code.copied() ? "check" : "copy"} accessibilityLabel={code.copied() ? "Copied" : "Copy code"} hint="Copy code" onPress={() => code.copy((at() as { userCode: string }).userCode)} />
          </View>
          <LinkButtons url={(at() as { url: string }).url} />
        </>
      ) : null}
      {kind() === "credentials" ? (
        <>
          <If when={fields()?.url}>{(url) => <VendorPage program={props.program} url={url()} />}</If>
          <Each of={fields()?.fields ?? []} key={(field) => field.name}>
            {(field) => (
              <Field label={field().label} help={field().secret ? `${props.program} keeps it. Vanish does not save it.` : undefined}>
                <Input accessibilityLabel={field().label} masked={field().secret} value={values()[field().name] ?? ""} onChange={(text) => values.set({ ...values(), [field().name]: text })} />
              </Field>
            )}
          </Each>
          <View class="flex-row">
            <Button size="sm" label="Continue" onPress={() => props.onAnswer(untracked(values))} />
          </View>
        </>
      ) : null}
    </View>
  );
}

/** The steps of a sign-in under way, or why the last one failed. Nothing while none runs. */
function Steps(props: { server: string; account: Account; auth: AuthState }) {
  const data = accountsData();
  const phase = computed(() => props.auth.phase);
  const go = (send: (flow: string) => Promise<void>) => {
    const { flow } = untracked(() => props.auth);
    if (flow) void attempt("Could not continue the sign-in", () => send(flow));
  };
  return (
    <>
      {phase() === "starting" || phase() === "verifying" ? (
        <View class="flex-row items-center gap-2" accessibilityLiveRegion="polite">
          <Spinner size="sm" />
          <Text class="text-sm text-muted-foreground">{phase() === "starting" ? "Starting the sign-in…" : "Checking your account…"}</Text>
        </View>
      ) : null}
      <If when={props.auth.phase === "waiting" ? props.auth.interaction : null}>
        {(interaction) => (
          <Step
            interaction={interaction()}
            program={programNames[props.account.provider]}
            onPasted={(text) => go((flow) => data.finishSignIn(props.server, props.account.id, flow, text))}
            onAnswer={(values) => go((flow) => data.answerSignIn(props.server, props.account.id, flow, interaction().id, values))}
          />
        )}
      </If>
      {phase() === "failed" ? (
        <View class="flex-row items-start gap-2" accessibilityLiveRegion="polite">
          <Icon name="circle-alert" size="sm" tone="destructive" class="mt-0.5" />
          <Text class="min-w-0 flex-1 text-sm text-destructive-foreground">{props.auth.message ?? "The sign-in did not finish. Try again."}</Text>
        </View>
      ) : null}
    </>
  );
}

/** Who is signed in, and the buttons to change that. */
export function SignInRow(props: { server: string; account: Account; title?: string; /** Begins by itself, once the program was found. */ begin?: boolean }) {
  const data = accountsData();
  const provider = untracked(() => props.account.provider);
  if (usesCliProfile(provider)) {
    const signIn = provider === "devin"
      ? "Run devin auth login on the computer running Vanish. Refresh here after signing in."
      : "Run grok login on the computer running Vanish. Refresh here after signing in.";
    return (
      <SettingsRow title={props.title ?? "CLI account"} description={props.account.status === "ready" ? "Refresh to check for new models or changes to your CLI account." : signIn}>
        <Button size="sm" variant="outline" label="Refresh" accessibilityLabel={`Refresh ${programNames[provider]} models`} disabled={!props.account.enabled || !props.account.installed} loading={data.state(props.server).checking} onPress={() => void attempt("Could not refresh the account", () => data.refresh(props.server, props.account.id))} />
      </SettingsRow>
    );
  }
  const auth = data.signIn(untracked(() => props.server), untracked(() => props.account.id));
  const methods = () => auth().methods;
  const method = signal<string | null>(null);
  const signedIn = computed(() => props.account.auth.status === "authenticated");
  const running = computed(() => isSigningIn(auth()));
  const choosable = computed(() => methods().length > 1 && props.account.installed);
  const program = () => programNames[props.account.provider];
  const start = () => void attempt("Could not start the sign-in", () => data.startSignIn(props.server, props.account.id, method()));
  const cancel = () => {
    const { flow } = untracked(auth);
    if (flow) void attempt("Could not cancel the sign-in", () => data.cancelSignIn(props.server, props.account.id, flow));
  };
  let begun = false;
  effect(() => {
    if (begun || !props.begin || !props.account.installed) return;
    begun = true;
    untracked(start);
  });
  const signOut = async () => {
    const name = props.account.name;
    if (!(await confirm({ title: `Sign out of “${name}”?`, description: `Chats that run with this account stop. Their history stays. ${program()} removes the sign-in from this account's folder.`, confirmLabel: "Sign out", destructive: true }))) return;
    void attempt("Could not sign out", () => data.signOut(props.server, props.account.id));
  };
  const words = () => {
    if (!props.account.installed) return props.account.status === "checking" ? "Checking…" : `Install ${program()} first.`;
    if (running()) return "Signing in…";
    if (signedIn()) return props.account.auth.label ?? "Signed in";
    return props.account.auth.status === "unknown" ? "Not checked yet." : "Not signed in.";
  };
  const open = computed(() => running() || auth().phase === "failed");
  return (
    <SettingsRow title={props.title ?? "Account"} description={words()} below={open() ? <Steps server={props.server} account={props.account} auth={auth()} /> : undefined}>
      <View class="max-w-full flex-row flex-wrap items-center gap-2">
        {running() ? (
          <Button size="sm" variant="outline" label="Cancel" accessibilityLabel="Cancel sign-in" onPress={cancel} />
        ) : (
          <>
            <If when={signedIn() ? props.account.auth.email : null}>{(email) => <Email email={email()} />}</If>
            {choosable() ? (
              <Select
                accessibilityLabel="Sign-in method"
                size="compact"
                class="min-w-44"
                options={methods().map((item) => ({ value: item.id, label: item.name, description: item.description ?? undefined }))}
                value={method() ?? methods()[0]!.id}
                onChange={method.set}
              />
            ) : null}
            <Button size="sm" variant={signedIn() ? "outline" : "default"} disabled={!props.account.installed} label={signedIn() ? "Change" : auth().phase === "failed" ? "Try again" : "Sign in"} accessibilityLabel={signedIn() ? "Change account" : undefined} hint={signedIn() ? "Sign in with another account" : undefined} onPress={start} />
            <If when={signedIn()}><Button size="sm" variant="destructive-outline" label="Sign out" onPress={() => void signOut()} /></If>
          </>
        )}
      </View>
    </SettingsRow>
  );
}
