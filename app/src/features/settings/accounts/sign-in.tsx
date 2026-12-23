// The vendor's own sign-in, shown as its program runs it: a page in the browser, a code to enter
// there or to bring back, or a key. Used by the providers page, "Add account" and the first run.
import { computed, signal, Text, untracked, View } from "nsh";
import { confirm } from "../../../shell/api";
import { Button, Field, Icon, Input, Select, SettingsRow, Spinner } from "../../../ui";
import type { Account, AuthInteraction } from "./data";
import { attempt, openWebPage, useCopy } from "./parts";
import { accountsData } from "./source";
import { isSigningIn, maskEmail, programNames } from "./words";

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

/** One field, and a button that sends what is in it. */
function Answer(props: { label: string; help: string; masked?: boolean; placeholder?: string; onSubmit: (text: string) => void }) {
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
        <Input class="min-w-0 flex-1" accessibilityLabel={props.label} placeholder={props.placeholder} masked={props.masked} value={text()} onChange={text.set} onSubmit={submit} invalid={tried() && !text().trim()} />
        <Button label="Continue" onPress={submit} />
      </View>
    </Field>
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

function Step(props: { interaction: AuthInteraction; program: string; onAnswer: (values: Record<string, string>) => void }) {
  const at = () => props.interaction;
  // The program sends its state again and again: a branch is built anew only when its kind changes, so that what is typed stays.
  const kind = computed(() => props.interaction.type);
  const accepts = computed(() => (props.interaction.type === "browser" ? props.interaction.accepts : null));
  const values = signal<Record<string, string>>({});
  const code = useCopy();
  return (
    <View class="gap-3">
      {kind() === "browser" ? (
        <>
          <Text class="text-sm text-muted-foreground">{`${props.program} opens its own sign-in page. Sign in there, then come back.`}</Text>
          <LinkButtons url={(at() as { url: string }).url} />
          {accepts() === "code" ? (
            <Answer label="Code" help="The page shows a code at the end. Paste it here." onSubmit={(text) => props.onAnswer({ code: text })} />
          ) : null}
          {accepts() === "url" ? (
            <Answer label="Address of the last page" help="Only needed when the last page does not load: copy its whole address." placeholder="http://localhost:1455/…" onSubmit={(text) => props.onAnswer({ url: text })} />
          ) : null}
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
      {kind() === "terminal" ? (
        <>
          <View class="rounded-lg border border-border bg-code px-3 py-2">
            <Text class="font-mono text-xs text-foreground">{(at() as { output: string }).output}</Text>
          </View>
          <Answer label="Your answer" help="Goes to the vendor's program as it is." onSubmit={(text) => props.onAnswer({ data: text })} />
        </>
      ) : null}
      {kind() === "credentials" ? (
        <>
          <Each of={(at() as Extract<AuthInteraction, { type: "credentials" }>).fields} key={(field) => field.name}>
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
export function SignInSteps(props: { server: string; account: Account }) {
  const data = accountsData();
  const auth = () => data.auth(props.server, props.account.id);
  const phase = computed(() => auth().phase);
  return (
    <>
      {phase() === "starting" || phase() === "verifying" ? (
        <View class="flex-row items-center gap-2" accessibilityLiveRegion="polite">
          <Spinner size="sm" />
          <Text class="text-sm text-muted-foreground">{phase() === "starting" ? "Starting the sign-in…" : "Checking your account…"}</Text>
        </View>
      ) : null}
      <If when={auth().phase === "waiting" ? auth().interaction : null}>
        {(interaction) => (
          <Step
            interaction={interaction()}
            program={programNames[props.account.provider]}
            onAnswer={(values) =>
              void attempt("Could not continue the sign-in", () => data.answerSignIn(props.server, props.account.id, interaction().id, values))
            }
          />
        )}
      </If>
      {phase() === "failed" ? (
        <View class="flex-row items-start gap-2" accessibilityLiveRegion="polite">
          <Icon name="circle-alert" size="sm" tone="destructive" class="mt-0.5" />
          <Text class="min-w-0 flex-1 text-sm text-destructive-foreground">{auth().message ?? "The sign-in did not finish. Try again."}</Text>
        </View>
      ) : null}
    </>
  );
}

/** Who is signed in, and the buttons to change that. */
export function SignInRow(props: { server: string; account: Account; title?: string }) {
  const data = accountsData();
  const auth = () => data.auth(props.server, props.account.id);
  const methods = () => data.methods(props.server, props.account.id);
  const method = signal<string | null>(null);
  const signedIn = computed(() => props.account.auth.status === "authenticated");
  const running = computed(() => isSigningIn(auth()));
  const choosable = computed(() => methods().length > 1 && props.account.installed);
  const program = () => programNames[props.account.provider];
  const start = () => void attempt("Could not start the sign-in", () => data.startSignIn(props.server, props.account.id, method()));
  const signOut = async () => {
    const name = props.account.name;
    if (!(await confirm({ title: `Sign out of “${name}”?`, description: `Chats that run with this account stop. Their history stays. ${program()} removes the sign-in from this account's folder.`, confirmLabel: "Sign out", destructive: true }))) return;
    void attempt("Could not sign out", () => data.signOut(props.server, props.account.id));
  };
  const words = () => {
    if (!props.account.installed) return `Install ${program()} first.`;
    if (running()) return "Signing in…";
    if (signedIn()) return props.account.auth.label ?? "Signed in";
    return props.account.auth.status === "unknown" ? "Not checked yet." : "Not signed in.";
  };
  const open = computed(() => running() || auth().phase === "failed");
  return (
    <SettingsRow title={props.title ?? "Account"} description={words()} below={open() ? <SignInSteps server={props.server} account={props.account} /> : undefined}>
      <View class="flex-row flex-wrap items-center justify-end gap-2">
        {running() ? (
          <Button size="sm" variant="outline" label="Cancel" accessibilityLabel="Cancel sign-in" onPress={() => void attempt("Could not cancel the sign-in", () => data.cancelSignIn(props.server, props.account.id))} />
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
            {signedIn() ? <Button size="sm" variant="destructive-outline" label="Sign out" onPress={() => void signOut()} /> : null}
          </>
        )}
      </View>
    </SettingsRow>
  );
}
