// Adding an account: which provider, a name and a color, then the vendor's own sign-in.
import { computed, signal, Text, untracked, View } from "nsh";
import type { Provider } from "../../../shell/api";
import { Button, ChoiceCards, Dialog, Field, Input, providerLabels, ProviderIcon } from "../../../ui";
import { ColorPicker } from "./color";
import { attempt } from "./parts";
import { ProgramRow } from "./program";
import { SignInRow } from "./sign-in";
import { accountsData } from "./source";
import { isSigningIn, programNames } from "./words";

const providers: readonly Provider[] = ["claude", "codex", "antigravity"];

export function AddAccount(props: { server: string; computer: string; open: boolean; onClose: () => void; onAdded: (id: string) => void }) {
  const data = accountsData();
  const provider = signal<Provider>("claude");
  const name = signal("");
  const color = signal<string | null>(null);
  const problem = signal<string | null>(null);
  const saving = signal(false);
  const added = signal<string | null>(null);
  const account = () => data.accounts(props.server).find((item) => item.id === added());
  const signedIn = computed(() => account()?.auth.status === "authenticated");
  const exists = computed(() => account() !== undefined);

  /** "Claude 2" when the owner gives none. */
  const freeName = () => {
    const names = new Set(data.accounts(props.server).map((item) => item.name));
    const label = providerLabels[provider()];
    for (let number = 2; ; number++) if (!names.has(`${label} ${number}`)) return names.has(label) ? `${label} ${number}` : label;
  };
  const close = () => {
    props.onClose();
    name.set("");
    color.set(null);
    problem.set(null);
    added.set(null);
  };
  const add = async () => {
    if (untracked(saving)) return;
    const wanted = untracked(name).trim() || untracked(freeName);
    const taken = untracked(() => data.accounts(props.server)).some((item) => item.name === wanted);
    problem.set(taken ? "Another account has this name." : null);
    if (taken) return;
    saving.set(true);
    await attempt("Could not add the account", async () => {
      const id = await data.add(props.server, { provider: untracked(provider), name: wanted, color: untracked(color) });
      added.set(id);
      props.onAdded(id);
      // Nothing to choose: the vendor's page is the next step anyway.
      if (untracked(() => data.install(props.server, untracked(provider))).phase === "installed" && untracked(() => data.methods(props.server, id)).length < 2) {
        await data.startSignIn(props.server, id, null);
      }
    });
    saving.set(false);
  };
  return (
    <Dialog
      open={props.open}
      onOpenChange={(open) => {
        if (!open) close();
      }}
      size="lg"
      title={account() ? `Sign in to “${account()!.name}”` : "Add account"}
      description={account() ? `${programNames[account()!.provider]} signs in by itself and keeps the sign-in. Vanish never sees it.` : `Another account on ${props.computer}. You choose which one a chat uses.`}
      footer={
        exists() ? (
          <Button variant={signedIn() ? "default" : "outline"} label={signedIn() ? "Done" : isSigningIn(data.auth(props.server, account()!.id)) ? "Continue later" : "Later"} onPress={close} />
        ) : (
          <>
            <Button variant="outline" label="Cancel" onPress={close} />
            <Button label="Add" accessibilityLabel="Add account" loading={saving()} onPress={() => void add()} />
          </>
        )
      }
    >
      <If
        when={account()}
        else={
          <View class="gap-4">
            <ChoiceCards
              accessibilityLabel="Provider"
              value={provider()}
              options={providers.map((value) => ({ value, label: providerLabels[value], leading: <ProviderIcon provider={value} /> }))}
              onChange={(value) => provider.set(value as Provider)}
            />
            <Field label="Name" error={problem() ?? undefined} help="Shown wherever the account can be chosen.">
              <View class="flex-row items-center gap-2">
                <Input class="min-w-0 flex-1" accessibilityLabel="Name" placeholder={freeName()} value={name()} onChange={name.set} onSubmit={() => void add()} invalid={problem() !== null} autoFocus />
                <ColorPicker value={color()} name="the new account" onChange={color.set} />
              </View>
            </Field>
          </View>
        }
      >
        {(item) => (
          <View class="overflow-hidden rounded-lg border border-border bg-card">
            <If when={!item().installed}>
              <ProgramRow server={props.server} account={item()} />
            </If>
            <SignInRow server={props.server} account={item()} />
            {signedIn() ? <Text class="border-t border-border px-4 py-3 text-sm text-muted-foreground">Ready. It can be chosen in every new chat.</Text> : null}
          </View>
        )}
      </If>
    </Dialog>
  );
}
