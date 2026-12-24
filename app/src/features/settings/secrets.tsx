// Password managers that the variables of accounts are read from, so that no value is saved in Vanish.
import { signal, Text, View } from "nsh";
import type { SecretStore } from "vanish-native";
import { attempt, confirm } from "../../shell/api";
import { Button, Dialog, Field, Input, SettingsRow, toast } from "../../ui";
import { maskEmail } from "./accounts/words";
import { errorText } from "./asked";
import { DamagedFiles } from "./damaged-file";
import { PageColumn } from "./page";
import { ScopeBar } from "./ScopeBar";
import { serverInText } from "./scope";
import { EachServer, LoadingRows, serverValue } from "./servers";
import { settingsData } from "./source";

interface Editing {
  server: string;
  store: SecretStore | null;
}

function StoreDialog(props: { editing: Editing; onClose: () => void }) {
  const { server, store } = props.editing;
  const name = signal(store?.label ?? "");
  const account = signal(store?.account ?? "");
  const tried = signal(false);
  const saving = signal(false);
  const failure = signal<string | null>(null);
  const problem = () => (tried() ? settingsData().SecretStores.problem(server, store?.id ?? null, name(), account()) : null);
  const save = async () => {
    tried.set(true);
    if (saving() || settingsData().SecretStores.problem(server, store?.id ?? null, name(), account())) return;
    saving.set(true);
    failure.set(null);
    try {
      await settingsData().SecretStores.save(server, store?.id ?? null, name().trim(), account().trim());
      props.onClose();
    } catch (error) {
      failure.set(errorText(error));
      saving.set(false);
    }
  };
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={store ? `Edit ${store.label}` : "Add a 1Password account"}
      description={`Variables of accounts on ${serverInText(server)} can read values from it by name. The program op reads them on that server when an agent starts.`}
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button label={store ? "Save changes" : "Add account"} loading={saving()} onPress={() => void save()} />
        </>
      }
    >
      <Field label="Name" error={problem()?.name ?? undefined}>
        <Input accessibilityLabel="Name" placeholder="Personal" value={name()} autoFocus invalid={Boolean(problem()?.name)} onChange={name.set} onSubmit={() => void save()} />
      </Field>
      <Field label="Account" error={problem()?.account ?? undefined} help="The short name, the sign-in address without https://, or the ID that op account list shows.">
        <Input accessibilityLabel="Account" placeholder="my.1password.com" value={account()} invalid={Boolean(problem()?.account)} onChange={account.set} onSubmit={() => void save()} />
      </Field>
      <If when={failure()}><Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{failure()}</Text></If>
    </Dialog>
  );
}

/** An account name can be a mail address: it shows in full only on a press. */
function Account(props: { value: string }) {
  const shown = signal(false);
  const secret = () => props.value.includes("@");
  return (
    <View class="flex-row items-center gap-1">
      <Text class="text-xs text-muted-foreground">{`1Password · ${secret() && !shown() ? maskEmail(props.value) : props.value}`}</Text>
      <If when={secret()}><Button size="icon-xs" variant="ghost-muted" icon={shown() ? "eye-off" : "eye"} accessibilityLabel={shown() ? "Hide the account" : "Show the account"} onPress={() => shown.set(!shown())} /></If>
    </View>
  );
}

function Stores(props: { server: string; onEdit: (store: SecretStore) => void }) {
  const stores = serverValue(settingsData().SecretStores, () => props.server);
  const remove = async (store: SecretStore) => {
    const sure = await confirm({
      title: `Remove ${store.label}?`,
      description:
        store.uses.length === 0
          ? "Nothing reads from it. The secrets themselves stay where they are."
          : `These read from it and lose their value: ${store.uses.join(", ")}. The secrets themselves stay where they are.`,
      confirmLabel: "Remove",
      destructive: true,
    });
    if (sure && (await attempt(`Could not remove ${store.label}`, settingsData().SecretStores.remove(props.server, store.id)))) toast({ type: "success", title: `Removed ${store.label}` });
  };
  return (
    <If when={stores()} else={<LoadingRows />}>
      {(list) => (
        <View>
          <If when={list().length === 0}><SettingsRow title="No password manager" description="Add a 1Password account, then choose it as the source of a variable under Providers." /></If>
          <Each of={list()} key={(store) => store.id}>
            {(store) => (
              <SettingsRow title={store().label} note={store().supported ? <Account value={store().account ?? ""} /> : <Text class="text-xs text-muted-foreground">Vanish does not know this kind of password manager.</Text>}>
                <View class="flex-row items-center gap-1">
                  <If when={store().supported}><Button size="sm" variant="ghost" label="Edit" accessibilityLabel={`Edit ${store().label}`} onPress={() => props.onEdit(store())} /></If>
                  <Button size="sm" variant="ghost" label="Remove" accessibilityLabel={`Remove ${store().label}`} onPress={() => void remove(store())} />
                </View>
              </SettingsRow>
            )}
          </Each>
        </View>
      )}
    </If>
  );
}

export function SecretsPage() {
  const editing = signal<Editing | null>(null);
  return (
    <PageColumn>
      <ScopeBar projects={false} />
      <DamagedFiles />
      <EachServer
        title="Secret providers"
        description="Where variables of accounts can be read from, so that their values are not saved in Vanish."
        actions={(server) => <Button size="sm" variant="outline" icon="plus" label="Add provider" onPress={() => editing.set({ server, store: null })} />}
      >
        {(server) => <Stores server={server} onEdit={(store) => editing.set({ server, store })} />}
      </EachServer>
      <If when={editing()}>{(open) => <StoreDialog editing={open()} onClose={() => editing.set(null)} />}</If>
    </PageColumn>
  );
}
