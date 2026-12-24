// A newer version of Vanish: what is new in it, how far an update is, and the quiet notice.
import { openUrl, signal, Text, View } from "nsh";
import { Button, cx, Icon, ListRow, Popover, Progress, ScrollArea } from "../ui";
import { onPhone } from "../ui/form";
import { navigate } from "./navigation";
import { announcedVersion, cancelUpdate, hideUpdate, newVersion, update, updateProgress, updateStep, updateTrouble } from "./updates";

const RELEASES = "https://github.com/RusticStack/Vanish/releases/latest";

/** The notes of a release: headings, and lines that start with a dash. */
export function ReleaseNotes(props: { notes: string }) {
  const size = onPhone() ? "text-sm" : "text-xs";
  const lines = () => props.notes.split("\n").map((line) => line.trim()).filter(Boolean);
  return (
    <View class="gap-1" role="group" accessibilityLabel="What is new">
      <Each of={lines()} key={(_, at) => at}>
        {(line) => (
          <If
            when={line().startsWith("- ")}
            else={<Text class={cx("pt-1 font-medium text-foreground", size)}>{line().replace(/^#+ /, "")}</Text>}
          >
            <View class="flex-row gap-2">
              <View class={cx("size-1 rounded-full bg-muted-foreground", onPhone() ? "mt-2" : "mt-1.5")} />
              <Text class={cx("min-w-0 flex-1 text-muted-foreground select-text", size)}>{line().slice(2)}</Text>
            </View>
          </If>
        )}
      </Each>
    </View>
  );
}

/** What goes on with the update, in a sentence. */
export function updateText() {
  switch (updateStep()) {
    case "looking":
      return "Looking for a new version…";
    case "downloading":
      return "Downloading the new version…";
    case "waiting":
      return "Downloaded. Vanish starts again as soon as no agent on this computer works.";
    case "installing":
      return onPhone() ? "Android asks whether to install it." : "Vanish starts again in a moment.";
    default:
      return newVersion()?.installs === false ? "Vanish may not write to the folder it is in. Install the new version there yourself." : updateTrouble();
  }
}

export function UpdateProgress() {
  return (
    <If when={updateStep() === "downloading"}>
      <Progress value={updateProgress()} accessibilityLabel="Download of the new version" />
    </If>
  );
}

/** The one button that fits: update, stop it, or get the new version by hand. */
export function UpdateButton() {
  const stops = () => updateStep() === "downloading" || updateStep() === "waiting";
  return (
    <If when={stops()} else={
      <If
        when={newVersion()?.installs !== false}
        else={<Button variant="outline" size="sm" label="Open the release" onPress={() => void openUrl(RELEASES)} />}
      >
        <Button size="sm" label="Update" loading={updateStep() !== "idle"} disabled={updateStep() !== "idle"} onPress={() => void update()} />
      </If>
    }>
      <Button variant="outline" size="sm" label="Cancel" accessibilityLabel="Cancel the update" onPress={cancelUpdate} />
    </If>
  );
}

/** In the sidebar's foot, only while there is a newer version. */
export function UpdateNotice() {
  const open = signal(false);
  const close = () => {
    open.set(false);
    hideUpdate();
  };
  return (
    <If when={announcedVersion()}>
      {(found) => (
        <Popover
          open={open()}
          onOpenChange={open.set}
          placement="top"
          align="start"
          width="md"
          trigger={<Button variant="ghost" size="sm" icon="circle-arrow-up" label={updateStep() === "idle" ? "Update" : "Updating"} accessibilityLabel={`Vanish ${found().version} is available`} expanded={open()} />}
        >
          <View class="gap-3">
            <View class="gap-1">
              <Text class="text-sm font-medium text-popover-foreground" role="header">{`Vanish ${found().version} is available`}</Text>
              <If when={updateText()}>{(text) => <Text class="text-xs text-muted-foreground">{text()}</Text>}</If>
            </View>
            <UpdateProgress />
            <If when={found().notes}>
              <ScrollArea class="max-h-64"><ReleaseNotes notes={found().notes} /></ScrollArea>
            </If>
            <View class="flex-row justify-end gap-2">
              <If when={updateStep() === "idle"}><Button variant="ghost" size="sm" label="Not now" onPress={close} /></If>
              <UpdateButton />
            </View>
          </View>
        </Popover>
      )}
    </If>
  );
}

/** On a phone: a row over the settings that leads to the page with the update. */
export function UpdateRow() {
  return (
    <If when={newVersion()}>
      {(found) => (
        <View class="overflow-hidden rounded-2xl border border-border bg-card p-1">
          <ListRow title={`Vanish ${found().version} is available`} icon="circle-arrow-up" trailing={<Icon name="chevron-right" size="sm" />} onPress={() => navigate({ name: "settings", page: "about" })} />
        </View>
      )}
    </If>
  );
}
