import { computed, Text, View } from "nsh";
import { confirm, findProject } from "../../../shell/api";
import { Button, Icon, Select, SettingsRow, Spinner, Switch } from "../../../ui";
import { AccountIcon, ColorPicker } from "./color";
import type { Account } from "./data";
import { DraftInput } from "./draft-input";
import { fieldValue, visibleFields } from "./fields";
import { Limits } from "./limits";
import { Models } from "./models";
import { attempt, Section } from "./parts";
import { ProgramRow, UpdateRow } from "./program";
import { SignInRow } from "./sign-in";
import { accountsData } from "./source";
import { Variables } from "./variables";
import { programNames, statusLabel, statusTone, usesCliProfile, versionLabel } from "./words";

function StatusRow(props: { account: Account }) {
  const mark = () => {
    const tone = statusTone(props.account);
    return tone === "ok" ? ({ name: "circle-check", tone: "success" } as const) : tone === "attention" ? ({ name: "triangle-alert", tone: "warning" } as const) : ({ name: "circle-minus", tone: "muted" } as const);
  };
  return (
    <SettingsRow title="Status" description={usesCliProfile(props.account.provider) && props.account.auth.status === "unauthenticated" ? undefined : props.account.message ?? undefined}>
      <View class="flex-row items-center gap-1.5" accessibilityLiveRegion="polite">
        {props.account.status === "checking" ? <Spinner size="sm" /> : <Icon name={mark().name} size="sm" tone={mark().tone} />}
        <Text class="text-sm text-foreground">{statusLabel(props.account)}</Text>
      </View>
    </SettingsRow>
  );
}

/** One account for all new chats, whatever the provider: choosing it here replaces the one before. */
function DefaultRow(props: { server: string; account: Account; starting: string | null }) {
  const data = accountsData();
  const isDefault = computed(() => props.account.defaultModel !== null);
  const usable = computed(() => props.account.enabled && props.account.models.some((model) => !model.hidden));
  const words = () => {
    if (isDefault()) {
      return props.account.enabled
        ? `They start with this account and ${props.account.defaultModel}, unless a project has its own choice.`
        : "They should start with this account, but it is off. Turn it on, or let Vanish choose.";
    }
    if (!props.account.enabled) return "Turn this account on first to start new chats with it.";
    if (!props.account.installed) return `Install ${programNames[props.account.provider]} first to start new chats with it.`;
    if (!usable()) return "Sign in first to start new chats with this account.";
    return props.starting ? `They start with “${props.starting}” now.` : "Vanish chooses the account now.";
  };
  const set = (id: string | null) => void attempt("Could not change the account for new chats", () => data.setDefault(props.server, id));
  return (
    <SettingsRow title="New chats" description={words()}>
      {isDefault() ? (
        <Button size="sm" variant="outline" label="Let Vanish choose" onPress={() => set(null)} />
      ) : (
        <Button size="sm" variant="outline" label="Use for new chats" disabled={!usable()} onPress={() => set(props.account.id)} />
      )}
    </SettingsRow>
  );
}

function ProjectsRow(props: { server: string; account: Account }) {
  const data = accountsData();
  // A project that is gone may have left its choice behind.
  const without = computed(() => props.account.offIn.filter((id) => findProject(props.server, id)));
  const names = () => {
    const all = without().map((id) => findProject(props.server, id)?.title ?? "");
    return all.length > 1 ? `${all.slice(0, -1).join(", ")} and ${all[all.length - 1]}` : all[0];
  };
  const everywhere = async () => {
    const { server, account } = props;
    for (const project of without()) await data.useInProject(server, account.id, project, true);
  };
  return (
    <If when={props.account.enabled && without().length > 0}>
      <SettingsRow title="Projects" description={`Not used in ${names()}.`}>
        <Button size="sm" variant="outline" label="Use in all projects" onPress={() => void attempt("Could not change the account", everywhere)} />
      </SettingsRow>
    </If>
  );
}

function ProgramSettings(props: { server: string; account: Account }) {
  const data = accountsData();
  const save = (key: string, value: string) => {
    const config = { ...props.account.config };
    if (value) config[key] = value;
    else delete config[key];
    void attempt("Could not save the setting", () => data.change(props.server, props.account.id, { config }));
  };
  return (
    <Section title="Program settings" description="A running chat gets a change with its next start.">
      <Each of={visibleFields(props.account.provider, props.account.config)} key={(field) => field.key}>
        {(field) => (
          <SettingsRow title={field().label} description={field().description}>
            {field().control === "select" ? (
              <Select class="w-56" accessibilityLabel={field().label} placeholder="Choose one" options={field().options ?? []} value={fieldValue(field(), props.account.config)} onChange={(value) => save(field().key, value === field().options?.[0]?.value ? "" : value)} />
            ) : (
              <DraftInput
                accessibilityLabel={field().label}
                // A saved secret is not known here, only that there is one.
                value={field().control === "secret" ? "" : fieldValue(field(), props.account.config)}
                placeholder={field().control === "secret" && props.account.config[field().key] ? "Saved. Type to replace it" : field().placeholder}
                masked={field().control === "secret"}
                check={field().check}
                onCommit={(value) => save(field().key, value)}
              />
            )}
          </SettingsRow>
        )}
      </Each>
    </Section>
  );
}

export function AccountDetails(props: { server: string; account: Account; several: boolean; starting: string | null; now: number }) {
  const data = accountsData();
  const resettable = computed(() => props.account.builtIn && props.account.changed);
  const reset = async () => {
    const { id, name } = props.account;
    if (!(await confirm({ title: `Reset “${name}”?`, description: "Its name, color, program settings and variables go back to how they came. The sign-in stays.", confirmLabel: "Reset", destructive: true }))) return;
    void attempt("Could not reset the account", () => data.reset(props.server, id));
  };
  const remove = async () => {
    const { id, name, provider } = props.account;
    if (!(await confirm({ title: `Remove “${name}”?`, description: `Vanish forgets the account and its settings. ${programNames[provider]}'s own folder stays, and so do the chats.`, confirmLabel: "Remove", destructive: true }))) return;
    void attempt("Could not remove the account", () => data.remove(props.server, id));
  };
  return (
    <View class="min-w-0 flex-1" role="region" accessibilityLabel={props.account.name}>
      <View class="min-h-14 flex-row items-center gap-3 px-4 pt-2">
        <AccountIcon provider={props.account.provider} color={props.account.color} />
        <Text class="min-w-0 shrink text-lg font-semibold text-foreground truncate" role="header">{props.account.name}</Text>
        <If when={props.account.version}><Text class="text-xs text-muted-foreground">{versionLabel(props.account.version)}</Text></If>
        <View class="flex-1" />
        <If when={resettable()}><Button size="icon-sm" variant="ghost-muted" icon="undo-2" accessibilityLabel={`Reset ${props.account.name}`} hint="Reset to defaults" onPress={() => void reset()} /></If>
        <If when={!props.account.builtIn}>
          <Button size="icon-sm" variant="ghost-destructive" icon="trash-2" accessibilityLabel={`Remove ${props.account.name}`} hint="Remove account" onPress={() => void remove()} />
        </If>
      </View>
      <View class="pb-2">
        <StatusRow account={props.account} />
        <UpdateRow server={props.server} account={props.account} />
        <SettingsRow title="Name" description="Shown wherever the account can be chosen.">
          <View class="flex-row items-center gap-1">
            <ColorPicker value={props.account.color} name={props.account.name} onChange={(color) => void attempt("Could not change the color", () => data.change(props.server, props.account.id, { color }))} />
            <DraftInput accessibilityLabel="Name" value={props.account.name} check={(value) => (value ? null : "Enter a name.")} onCommit={(name) => void attempt("Could not rename the account", () => data.change(props.server, props.account.id, { name }))} />
          </View>
        </SettingsRow>
        <If when={props.several}>
          <DefaultRow server={props.server} account={props.account} starting={props.starting} />
        </If>
        <ProjectsRow server={props.server} account={props.account} />
        <If when={!usesCliProfile(props.account.provider)}>
          <SettingsRow title="Usage access" description={`Lets Vanish read what ${programNames[props.account.provider]} wrote about past use, for the usage page.`}>
            <Switch checked={props.account.usageAccess} accessibilityLabel="Usage access" onChange={(usageAccess) => void attempt("Could not change the usage access", () => data.change(props.server, props.account.id, { usageAccess }))} />
          </SettingsRow>
        </If>
      </View>
      <Section title="Setup">
        <ProgramRow server={props.server} account={props.account} />
        <SignInRow server={props.server} account={props.account} />
      </Section>
      <If when={!usesCliProfile(props.account.provider)}><Limits account={props.account} now={props.now} /></If>
      <Models server={props.server} account={props.account} />
      <ProgramSettings server={props.server} account={props.account} />
      <If when={!usesCliProfile(props.account.provider)}><Variables server={props.server} account={props.account} /></If>
    </View>
  );
}
