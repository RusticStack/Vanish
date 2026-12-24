// A setting's row: what it is, where its value comes from, how to put it back, and whether it is saved.
import { effect, Text, untracked, View, type JSX, type ViewRef } from "nsh";
import { ServerSettings, type Setting, type ValueSource } from "vanish-native";
import { Button, cx, Popover, SettingsRow } from "../../ui";
import { client, findProject } from "../../shell/api";
import { bind, type Bound } from "./bound";
import type { Entry } from "./catalogue/types";
import { Control } from "./control";
import { revealed } from "./reveal";
import { scope, setScope } from "./scope";
import { serversInView } from "./servers";
import { settingsData } from "./source";

/** A value in the words of its control. */
export function valueText(entry: Entry, value: unknown): string {
  if (entry.kind === "choice") {
    const text = JSON.stringify(value);
    const choice = entry.choices.find((item) => JSON.stringify(item.value) === text);
    if (choice) return choice.label;
  }
  if (entry.kind === "switch") return value === ("on" in entry ? entry.on : true) ? "On" : "Off";
  if (entry.kind === "days") return value === null ? "Off" : `${value} days`;
  if (value === null || value === undefined || value === "") return "Not set";
  if (typeof value === "object") return "model" in value ? String(value.model) : "Set";
  return String(value);
}

const sourceNames: Record<ValueSource, string> = {
  builtIn: "Built in",
  server: "All projects",
  projectFile: "The repository's project file",
  project: "This project",
};

function Line(props: { name: string; value: string; decides?: boolean }) {
  return (
    <View class="flex-row items-center gap-4">
      <Text class={props.decides ? "min-w-0 flex-1 text-xs text-foreground" : "min-w-0 flex-1 text-xs text-muted-foreground"}>{props.name}</Text>
      <Text class={props.decides ? "max-w-40 truncate text-xs font-medium text-foreground" : "max-w-40 truncate text-xs text-muted-foreground"}>{props.value}</Text>
    </View>
  );
}

/** In a project: which place decides the value, and what the others say. */
function SourceMark(props: { entry: Entry; path: string; setting: Setting }) {
  const summary = () =>
    props.setting.source === "project" ? "Set for this project" : props.setting.source === "projectFile" ? "From the project file" : "Inherited";
  return (
    <Popover
      width="md"
      padding="compact"
      trigger={<Button variant="ghost-muted" size="micro" label={summary()} accessibilityLabel={`${props.entry.title}: ${summary()}. Show where the value comes from`} />}
    >
      <View class="gap-2 py-1">
        <Text class="text-xs font-medium text-foreground">Where the value comes from</Text>
        <Each of={ServerSettings.layers(scope(), props.path)} key={(layer) => layer.source}>
          {(layer) => <Line name={sourceNames[layer().source]} value={valueText(props.entry, layer().value)} decides={layer().source === props.setting.source} />}
        </Each>
      </View>
    </Popover>
  );
}

/** For all projects: which of them go their own way. */
function OverrideMark(props: { entry: Entry; path: string; setting: Setting }) {
  const count = () => props.setting.projects.length;
  return (
    <Popover
      width="md"
      padding="compact"
      trigger={
        <Button
          variant="ghost-muted"
          size="micro"
          label={count() === 1 ? "1 project differs" : `${count()} projects differ`}
          accessibilityLabel={`${props.entry.title}: ${count()} projects set it themselves. Show them`}
        />
      }
    >
      <View class="gap-1 py-1">
        <Text class="text-xs font-medium text-foreground">Projects that set this themselves</Text>
        <Each of={props.setting.projects} key={(at) => `${at.server}/${at.project}`}>
          {(at) => (
            <View class="flex-row items-center gap-1">
              <Button
                variant="ghost"
                size="xs"
                class="min-w-0 flex-1 justify-start"
                label={findProject(at().server, at().project)?.title ?? "A removed project"}
                hint="Show this project's settings"
                onPress={() => setScope(at())}
              />
              <Button
                variant="ghost-muted"
                size="icon-xs"
                icon="undo-2"
                accessibilityLabel={`Reset it in ${findProject(at().server, at().project)?.title ?? "a removed project"}`}
                hint="Use the shared value"
                onPress={() => ServerSettings.reset(at(), props.path)}
              />
            </View>
          )}
        </Each>
      </View>
    </Popover>
  );
}

/** What stands in the way of a change, and what the user can do about it. */
function SaveNote(props: { bound: Bound; path: string }) {
  const setting = () => props.bound.server();
  const away = () => {
    const at = scope();
    const names = client().connections().filter((connection) => !connection.connected && (!at.server || connection.server === at.server));
    return names.length === 1 ? names[0]!.label : "The server";
  };
  const text = () => {
    const now = setting();
    if (now === null) return client().connections().some((connection) => connection.connected) ? "Loading…" : "Connect to a server to see and change this.";
    if (now.serverOnly) return "This belongs to the whole server. Choose All projects to change it.";
    if (now.save === "failed") return serversInView().some(({ server }) => settingsData().SettingsFile.now(server)) ? "Not saved: The settings file is damaged. Repair it, then try again." : `Not saved: ${now.error}`;
    if (now.save === "waiting") return `Not saved yet: ${away()} is away. It is saved when the connection is back.`;
    return now.mixed ? "The servers differ. A change goes to all of them." : null;
  };
  const failed = () => setting()?.save === "failed";
  const tone = () => (failed() ? "text-destructive-foreground" : setting()?.serverOnly ? "text-muted-foreground" : "text-warning-foreground");
  return (
    <If when={text()}>
      {(line) => (
        <View class="flex-row flex-wrap items-center gap-x-2 pt-0.5" accessibilityLiveRegion="polite">
          <Text class={cx("min-w-0 shrink text-xs", tone())}>{line()}</Text>
          <If when={failed()}><Button variant="link" size="micro" label="Try again" onPress={() => ServerSettings.retry(untracked(scope), props.path)} /></If>
          <If when={failed() || setting()?.save === "waiting"}>
            <Button variant="link" size="micro" label="Undo" onPress={() => ServerSettings.discard(untracked(scope), props.path)} />
          </If>
        </View>
      )}
    </If>
  );
}

function Mark(props: { entry: Entry; bound: Bound }) {
  const path = props.entry.server;
  const setting = () => props.bound.server();
  return (
    <View class="flex-row items-center gap-1">
      <If when={props.bound.changed() && !props.bound.locked()}>
        <Button
          variant="ghost-muted"
          size="icon-micro"
          icon="undo-2"
          accessibilityLabel={`Reset ${props.entry.title}`}
          hint={path && scope().project ? "Use the inherited value" : "Reset to default"}
          onPress={props.bound.reset}
        />
      </If>
      <If when={path && setting() && scope().project && !setting()!.serverOnly}><SourceMark entry={props.entry} path={path!} setting={setting()!} /></If>
      <If when={path && setting() && setting()!.projects.length > 0}><OverrideMark entry={props.entry} path={path!} setting={setting()!} /></If>
    </View>
  );
}

/** The row of a catalogue entry. A page with a control of its own gives it as `children`. */
export function SettingRow(props: { entry: Entry; bound?: Bound; description?: string; note?: JSX.Element; children?: JSX.Element; below?: JSX.Element }) {
  const entry = props.entry;
  const bound = props.bound ?? bind(entry);
  let node: ViewRef | null = null;
  const here = () => revealed() === entry.id;
  effect(() => {
    if (here()) node?.reveal({ vertical: "center" });
  });
  const description = () => props.description ?? (typeof entry.description === "function" ? entry.description() : entry.description);
  const wide = entry.kind === "text" && entry.lines === true;
  return (
    <SettingsRow
      ref={(ref) => {
        node = ref;
      }}
      title={entry.title}
      description={description()}
      highlighted={here()}
      mark={<Mark entry={entry} bound={bound} />}
      note={
        <>
          {props.note}
          <If when={entry.server}><SaveNote bound={bound} path={entry.server!} /></If>
        </>
      }
      below={wide ? <Control entry={entry} bound={bound} /> : props.below}
    >
      {props.children ?? (wide ? null : <Control entry={entry} bound={bound} />)}
    </SettingsRow>
  );
}
