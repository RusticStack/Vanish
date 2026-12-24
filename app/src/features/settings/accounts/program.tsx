// The vendor's program on a computer: whether it is there, and getting or updating it.
import { computed, Text, untracked, View } from "nsh";
import { Button, Icon, Progress, SettingsRow } from "../../../ui";
import type { Account, ProgramUpdate } from "./data";
import { attempt, openWebPage, useCopy } from "./parts";
import { accountsData } from "./source";
import { guides, isInstalling, programNames, programText, versionLabel } from "./words";

/** Installed or not, with an installation that can be stopped. */
export function ProgramRow(props: { server: string; account: Account }) {
  const data = accountsData();
  const state = data.install(untracked(() => props.server), untracked(() => props.account.id));
  const name = () => programNames[props.account.provider];
  const install = () => void attempt(`Could not install ${name()}`, () => data.startInstall(props.server, props.account.id));
  const cancel = () => {
    const { operation } = untracked(state);
    if (operation) void attempt("Could not stop the installation", () => data.cancelInstall(props.server, props.account.id, operation));
  };
  const installing = computed(() => isInstalling(state()));
  const installable = computed(() => !props.account.installed && props.account.canInstall && props.account.status !== "checking");
  const share = () => {
    const { downloadedBytes, totalBytes, phase } = state();
    return phase === "downloading" && totalBytes ? (downloadedBytes / totalBytes) * 100 : undefined;
  };
  return (
    <SettingsRow
      title={name()}
      description={programText(props.account, state())}
      below={installing() ? <Progress accessibilityLabel={`Installing ${name()}`} value={share()} /> : undefined}
    >
      <View class="max-w-full flex-row flex-wrap items-center gap-2">
        {installing() ? (
          <Button size="sm" variant="outline" label="Cancel" accessibilityLabel="Cancel installation" onPress={cancel} />
        ) : (
          <>
            <Button size="sm" variant="ghost-muted" icon="external-link" label="Guide" accessibilityLabel={`Installation guide for ${name()}`} onPress={() => void openWebPage(guides[props.account.provider])} />
            <If when={installable()}><Button size="sm" icon="download" label={state().phase === "failed" ? "Try again" : "Install"} accessibilityLabel={`Install ${name()}`} onPress={install} /></If>
          </>
        )}
      </View>
    </SettingsRow>
  );
}

/** A newer version, or one that is too old to work. */
export function UpdateRow(props: { server: string; account: Account }) {
  const data = accountsData();
  const update = () => props.account.update;
  const name = () => programNames[props.account.provider];
  const { copied, copy } = useCopy();
  const command = computed(() => (update() && update()!.phase !== "running" ? update()!.command : null));
  const canUpdate = computed(() => update()?.canUpdate ?? false);
  const versions = (found: ProgramUpdate) => {
    const now = versionLabel(props.account.version) ?? "Unknown version";
    const step = found.latestVersion ? `${now} → ${versionLabel(found.latestVersion)}` : now;
    return found.required && found.message ? `${found.message} ${step}` : step;
  };
  const start = () => void attempt(`Could not update ${name()}`, () => data.updateProgram(props.server, props.account.id));
  return (
    <If when={update()}>
      {(found) => (
        <SettingsRow
          title={found().required ? "This version does not work" : "Update available"}
          description={
            found().phase === "running"
              ? `Updating${found().latestVersion ? ` to ${versionLabel(found().latestVersion)}` : ""}…`
              : found().phase === "failed"
                ? (found().message ?? "The update did not finish. The old version still works.")
                : versions(found())
          }
          below={
            command() ? (
              <View class="flex-row items-center gap-2 rounded-lg border border-border bg-code py-1 pl-3 pr-1">
                <Text class="min-w-0 flex-1 font-mono text-xs text-foreground truncate">{command()}</Text>
                <Button variant="ghost-muted" size="icon-xs" icon={copied() ? "check" : "copy"} accessibilityLabel={copied() ? "Copied" : "Copy command"} hint="Copy command" onPress={() => copy(command()!)} />
              </View>
            ) : undefined
          }
        >
          <If when={found().required}><Icon name="triangle-alert" tone="warning" /></If>
          <If when={canUpdate()}><Button size="sm" loading={found().phase === "running"} label={found().phase === "failed" ? "Try again" : "Update"} accessibilityLabel={`Update ${name()}`} onPress={start} /></If>
        </SettingsRow>
      )}
    </If>
  );
}
