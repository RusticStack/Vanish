// Running the cleanup rules now, and what the last run did.
import { computed, List, signal, Text, View } from "nsh";
import type { CleanupEntry, CleanupRun } from "vanish-native";
import { attempt } from "../../shell/api";
import { Button, Icon, type IconName, type IconTone } from "../../ui";
import { useNow } from "./accounts/parts";
import { ago } from "./accounts/words";
import { serverBound } from "./bound";
import { bytesText } from "./bytes";
import type { Entry } from "./catalogue/types";
import { SettingRow } from "./row";
import { serverInText, serverName } from "./scope";
import { serverValue, serversInView } from "./servers";
import { settingsData } from "./source";

const rulePaths = [
  "browserArtifactsAfterDays", "logsAfterDays", "worktreeAfterDays", "worktreeSettledAfterDays", "worktreeOnMerge", "worktreeOnDelete", "worktreeUnchanged",
].map((rule) => `storageCleanup.${rule}`);

/** Whether any rule is on, for all projects or for one of its own. */
function useHasRules() {
  const rules = rulePaths.map(serverBound);
  return () => rules.some((rule) => (rule.value() !== null && rule.value() !== false) || (rule.server()?.projects.length ?? 0) > 0);
}

const outcomes: Record<CleanupEntry["outcome"], { icon: IconName; tone: IconTone; label: string }> = {
  removed: { icon: "trash-2", tone: "muted", label: "Removed" },
  kept: { icon: "shield-check", tone: "success", label: "Kept" },
  failed: { icon: "triangle-alert", tone: "destructive", label: "Failed" },
};

export const countsText = (run: CleanupRun) =>
  [`${run.removed} removed`, `${run.kept} kept`, run.failed > 0 ? `${run.failed} failed` : null].filter(Boolean).join(", ");

function EntryRow(props: { entry: CleanupEntry }) {
  const outcome = () => outcomes[props.entry.outcome];
  const size = () =>
    [props.entry.files !== null && props.entry.files !== undefined ? `${props.entry.files} files` : null, props.entry.bytes ? bytesText(props.entry.bytes) : null].filter(Boolean).join(" · ");
  return (
    <View class="flex-row gap-3 border-t border-border px-4 py-2.5">
      <Icon name={outcome().icon} size="sm" tone={outcome().tone} class="mt-0.5" />
      <View class="min-w-0 flex-1 gap-0.5">
        <Text class="text-sm text-foreground truncate">{props.entry.name}</Text>
        <Text class="text-xs text-muted-foreground">{`${outcome().label}. ${props.entry.reason}`}</Text>
        <If when={props.entry.path}><Text class="text-xs text-muted-foreground truncate">{props.entry.path}</Text></If>
        <If when={props.entry.thread}><Text class="text-xs text-muted-foreground truncate">{`Thread: ${props.entry.thread}`}</Text></If>
      </View>
      <Text class="text-xs text-muted-foreground">{size()}</Text>
    </View>
  );
}

function LastRun(props: { server: string; run: CleanupRun }) {
  const open = signal(false);
  return (
    <View class="border-t border-border">
      <View class="flex-row items-center gap-2 px-2 py-1">
        <Button
          variant="ghost-muted"
          size="sm"
          icon={open() ? "chevron-down" : "chevron-right"}
          label={serversInView().length > 1 ? `Last run on ${serverInText(props.server)}` : "Last run"}
          class="aria-expanded:bg-transparent hover:bg-accent"
          expanded={open()}
          onPress={() => open.update((value) => !value)}
        />
        <Text class="min-w-0 flex-1 text-right pr-2 text-xs text-muted-foreground truncate">{countsText(props.run)}</Text>
      </View>
      <If when={open()}>
        <If
          when={props.run.entries.length === 0}
          else={
            <View>
              <List each={props.run.entries} viewport="parent" keyExtractor={(entry) => entry.key} accessibilityLabel="What the last run did">
                {(entry) => <EntryRow entry={entry()} />}
              </List>
              <If when={props.run.omitted > 0}><Text class="border-t border-border px-4 py-2 text-xs text-muted-foreground">{`And ${props.run.omitted} more.`}</Text></If>
            </View>
          }
        >
          <Text class="border-t border-border px-4 py-3 text-xs text-muted-foreground">Nothing needed cleanup.</Text>
        </If>
      </If>
    </View>
  );
}

function ServerRun(props: { server: string }) {
  const state = serverValue(settingsData().Cleanup, () => props.server);
  return <If when={state()?.last}>{(run) => <LastRun server={props.server} run={run()} />}</If>;
}

function RunLine(props: { server: string }) {
  const state = serverValue(settingsData().Cleanup, () => props.server);
  const now = useNow();
  const text = () => {
    const known = state();
    if (known === null) return "Loading the last run…";
    if (known.last === null || known.last === undefined) return "Cleanup has not run yet.";
    const { finishedAt, bytesFreed, failed } = known.last;
    const freed = `Last run ${ago(finishedAt, now())}. ${bytesText(bytesFreed)} freed.`;
    return failed === 0 ? freed : `${freed} ${failed === 1 ? "1 item" : `${failed} items`} could not be removed.`;
  };
  return <Text class="text-xs text-muted-foreground">{serversInView().length > 1 ? `${serverName(props.server)}: ${text()}` : text()}</Text>;
}

const connected = () => serversInView().filter((server) => server.connected).map((server) => server.server);

export function DeleteNowRow(props: { entry: Entry }) {
  const hasRules = computed(useHasRules());
  const running = signal(false);
  const run = async () => {
    running.set(true);
    await Promise.all(connected().map((server) => attempt(`Could not clean up on ${serverInText(server)}`, settingsData().Cleanup.run(server))));
    running.set(false);
  };
  return (
    <View>
      <SettingRow
        entry={props.entry}
        note={
          hasRules() ? (
            <Each of={connected()} key={(server) => server}>
              {(server) => <RunLine server={server()} />}
            </Each>
          ) : (
            <Text class="text-xs text-muted-foreground">Turn on a cleanup rule to use this.</Text>
          )
        }
      >
        <Button
          variant="outline"
          size="sm"
          label={running() ? "Deleting…" : "Delete now"}
          loading={running()}
          disabled={!hasRules() || connected().length === 0}
          onPress={() => void run()}
        />
      </SettingRow>
      <Each of={connected()} key={(server) => server}>
        {(server) => <ServerRun server={server()} />}
      </Each>
    </View>
  );
}
