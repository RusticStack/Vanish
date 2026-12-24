// The vendor's program on a computer: whether it is there, and getting or updating it.
import { computed, Text, View } from "nsh";
import { confirm } from "../../../shell/api";
import { Button, Icon, Menu, Progress, SettingsRow } from "../../../ui";
import type { Account } from "./data";
import { attempt, openWebPage, useCopy } from "./parts";
import { accountsData } from "./source";
import { installText, isInstalling, programNames, versionLabel } from "./words";

/** Installed or not, with a download that can be cancelled. */
export function ProgramRow(props: { server: string; account: Account }) {
  const data = accountsData();
  const provider = () => props.account.provider;
  const state = () => data.install(props.server, provider());
  const name = () => programNames[provider()];
  const install = () => void attempt(`Could not install ${name()}`, () => data.startInstall(props.server, provider()));
  const remove = async () => {
    const program = name();
    if (!(await confirm({ title: `Remove ${program} from this computer?`, description: "Only the copy that Vanish downloaded. Accounts and chats stay.", confirmLabel: "Remove", destructive: true }))) return;
    void attempt(`Could not remove ${program}`, () => data.removeProgram(props.server, provider()));
  };
  const installing = computed(() => isInstalling(state()));
  const installed = computed(() => state().phase === "installed");
  const share = () => {
    const { downloadedBytes, totalBytes, phase } = state();
    return phase === "downloading" && totalBytes ? (downloadedBytes / totalBytes) * 100 : undefined;
  };
  return (
    <SettingsRow
      title={name()}
      description={installText(state(), props.account.version)}
      below={installing() ? <Progress accessibilityLabel={`Installing ${name()}`} value={share()} /> : undefined}
    >
      <View class="max-w-full flex-row flex-wrap items-center gap-2">
        {installing() ? (
          <Button size="sm" variant="outline" label="Cancel" accessibilityLabel="Cancel installation" onPress={() => void attempt("Could not cancel the installation", () => data.cancelInstall(props.server, provider()))} />
        ) : installed() ? (
          <Menu
            align="end"
            trigger={<Button size="icon-sm" variant="ghost-muted" icon="ellipsis" accessibilityLabel={`More for ${name()}`} hint="More" />}
            items={[
              { label: "Reinstall", icon: "download", onSelect: install },
              { label: "Open guide", icon: "external-link", onSelect: () => void openWebPage(state().documentationUrl) },
              state().canRemove && { label: "Remove…", icon: "trash-2", destructive: true, onSelect: () => void remove() },
            ]}
          />
        ) : (
          <>
            <Button size="sm" variant="ghost-muted" icon="external-link" label="Guide" accessibilityLabel={`Installation guide for ${name()}`} onPress={() => void openWebPage(state().documentationUrl)} />
            <Button size="sm" icon="download" label={state().phase === "failed" ? "Try again" : "Install"} accessibilityLabel={`Install ${name()}`} onPress={install} />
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
  const start = () => void attempt(`Could not update ${name()}`, () => data.updateProgram(props.server, props.account.provider));
  return (
    <If when={update()}>
      {(found) => (
        <SettingsRow
          title={found().required ? "This version is too old" : "Update available"}
          description={
            found().phase === "running"
              ? `Updating to ${versionLabel(found().latestVersion)}…`
              : found().phase === "failed"
                ? (found().message ?? "The update did not finish. The old version still works.")
                : `${versionLabel(props.account.version) ?? "Unknown version"} → ${versionLabel(found().latestVersion)}`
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
          {found().required ? <Icon name="triangle-alert" tone="warning" /> : null}
          {canUpdate() ? <Button size="sm" loading={found().phase === "running"} label={found().phase === "failed" ? "Try again" : "Update"} accessibilityLabel={`Update ${name()}`} onPress={start} /> : null}
        </SettingsRow>
      )}
    </If>
  );
}
