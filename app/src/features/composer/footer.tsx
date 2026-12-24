// The row under the text: what goes with the message and the button that sends it.
import { effect, Picker, signal, Text, View, type ViewRef } from "nsh";
import { Button as Press } from "nsh/base";
import { FileDialog } from "nsh/desktop";
import { Haptics } from "nsh/mobile";
import { OtherApps } from "vanish-native";
import { Button, cx, focusRing, Icon, Menu, onPhone, phone, Popover, press, Progress, Spinner, toast, tooltip, type IconName, type IconTone } from "../../ui";
import { attempt, registerCommands, shortcutFor } from "../../shell/api";
import type { Composing, NewFile, RuntimeMode, UsageWindow } from "./data";
import { tokenText, untilText } from "./logic";
import { instanceOf, runtimeModes } from "./modes";
import { hasKeys } from "./state";

/** The most one file can have; a larger one is refused before it is read. */
const MAX_FILE = 50 * 1024 * 1024;
/** The longer side of a phone's photo, in pixels: agents see no more. */
const PHOTO = 2000;

const pickPhotos = async (): Promise<NewFile[]> => (await Picker.pickImages({ multiple: true, maxDimension: PHOTO })).map(({ file }) => ({ file }));

async function takePhoto(): Promise<NewFile[]> {
  const photo = await OtherApps.takePhoto();
  return photo ? [{ file: photo.file }] : [];
}

/** By its path a file of any size can go: it is read only when it is copied. */
async function pickFiles(): Promise<NewFile[]> {
  if (!onPhone()) return (await FileDialog.openFiles()).map((path) => ({ path }));
  const picked = await Picker.pickFiles({ multiple: true, maxSize: MAX_FILE });
  for (const file of picked) if (!file.file) toast({ type: "error", title: `${file.name} is too large`, description: "A file can have up to 50 MB." });
  return picked.flatMap((item): NewFile[] => (item.file ? [{ file: item.file }] : []));
}

async function pickFolders(): Promise<NewFile[]> {
  return (await FileDialog.openFolders()).map((path) => ({ path }));
}

export function AttachButton(props: { data: Composing; disabled: boolean; ref: (view: ViewRef) => void; onFiles: (files: readonly NewFile[]) => void; onSecret: (() => void) | null; onClosed: () => void }) {
  const picking = signal(false);
  const pick = async (from: () => Promise<NewFile[]>, failure: string) => {
    if (picking()) return;
    picking.set(true);
    try {
      const files = await from();
      if (files.length > 0) props.onFiles(files);
    } catch (error) {
      toast({ type: "error", title: failure, description: error instanceof Error ? error.message : String(error) });
    } finally {
      picking.set(false);
      props.onClosed();
    }
  };
  const files = () => void pick(pickFiles, "Could not open the file picker");
  registerCommands([{ id: "composer.attach", title: "Attach files", icon: "paperclip", enabled: () => !props.disabled, run: files }], hasKeys(props.data));
  if (onPhone()) {
    return (
      <Menu
        items={[
          { label: "Photos", icon: "image", onSelect: () => void pick(pickPhotos, "Could not open the photos") },
          { label: "Camera", icon: "camera", onSelect: () => void pick(takePhoto, "Could not open the camera") },
          { label: "Files", icon: "file", onSelect: files },
          props.onSecret && { label: "Secret", icon: "key-round", onSelect: props.onSecret },
        ]}
        trigger={<Button ref={props.ref} variant="ghost-muted" size="icon-sm" icon="paperclip" accessibilityLabel="Attach" disabled={props.disabled} />}
      />
    );
  }
  return (
    <Menu
      placement="top"
      align="start"
      items={[
        { label: "Files…", icon: "paperclip", onSelect: files },
        // An agent on another computer cannot open a folder of this one.
        !props.data.server().remote && { label: "Folder…", icon: "folder", onSelect: () => void pick(pickFolders, "Could not open the folder picker") },
        props.onSecret && { label: "Secret…", icon: "key-round", onSelect: props.onSecret },
      ]}
      trigger={<Button ref={props.ref} variant="ghost-muted" size="icon-sm" icon="paperclip" accessibilityLabel="Attach" hint={props.onSecret ? "Attach files, a folder or a secret" : "Attach files or a folder"} disabled={props.disabled} />}
    />
  );
}

/** Whether the agent works or only plans. */
export function PlanSwitch(props: { data: Composing; disabled: boolean }) {
  const planning = () => props.data.interactionMode() === "plan";
  const offered = () => instanceOf(props.data.providers(), props.data.selection())?.supportsPlan ?? false;
  const change = () => void attempt("Could not change the mode", props.data.setInteractionMode(planning() ? "default" : "plan"));
  registerCommands([{ id: "composer.plan", title: "Switch between build and plan", icon: "list-todo", enabled: () => offered() && !props.disabled, run: change }], hasKeys(props.data));
  return (
    <If when={offered()}>
      <Button
        variant="ghost-muted"
        size={onPhone() && !planning() ? "icon-sm" : "sm"}
        icon={planning() ? "list-todo" : "hammer"}
        label={planning() ? "Plan" : onPhone() ? undefined : "Build"}
        selected={planning()}
        disabled={props.disabled}
        accessibilityLabel={planning() ? "Mode: plan" : "Mode: build"}
        hint={planning() ? "The agent plans and changes nothing. Press to build." : "The agent does the work. Press to plan first."}
        onPress={change}
      />
    </If>
  );
}

/** What the agent may do without asking. */
export function PermissionMenu(props: { data: Composing; size: "sm" | "xs"; disabled: boolean; onClosed: () => void }) {
  const open = signal(false);
  const mode = () => runtimeModes[props.data.runtimeMode()];
  const offered = (): readonly RuntimeMode[] => instanceOf(props.data.providers(), props.data.selection())?.runtimeModes ?? [];
  const usual = () => props.data.runtimeMode() === "full-access";
  /** What the user's own settings of the agent turn off, asked again each time the list opens. */
  const off = signal<ReadonlyMap<RuntimeMode, string>>(new Map());
  effect(() => {
    if (!open()) return;
    // The server refuses such a mode too: without an answer it is only not said beforehand.
    void props.data.modeLimits().then((limits) => off.set(new Map(limits.map(({ mode, why }) => [mode, why]))), () => off.set(new Map()));
  });
  registerCommands([{ id: "composer.mode", title: "Choose permissions", icon: "shield", enabled: () => !props.disabled, run: () => open.update((on) => !on) }], hasKeys(props.data));
  const change = (value: RuntimeMode) => {
    open.set(false);
    void attempt("Could not change the permissions", props.data.setRuntimeMode(value)).then(props.onClosed);
  };
  return (
    <Popover
      open={open()}
      onOpenChange={(on) => {
        open.set(on);
        if (!on) props.onClosed();
      }}
      placement="top"
      align="end"
      padding="none"
      class={onPhone() ? "p-2" : "w-80 p-1"}
      trigger={
        <Button
          variant="ghost-muted"
          size={onPhone() && props.size === "sm" ? "icon-sm" : props.size}
          icon={mode().icon}
          label={props.size === "sm" && (usual() || onPhone()) ? undefined : mode().label}
          accessibilityLabel={`Permissions: ${mode().label}`}
          hint={`Permissions: ${mode().label}`}
          keys={shortcutFor("composer.mode")}
          disabled={props.disabled}
          expanded={open()}
          testID="permissions"
        />
      }
    >
      <View role="radiogroup" accessibilityLabel="Permissions">
        <Text class="px-2 py-1.5 text-xs font-medium text-muted-foreground">Permissions</Text>
        <Each of={offered()} key={(value) => value}>
          {(value) => (
            <Press
              class={cx("flex-row items-center gap-2.5 rounded-md px-2 py-1.5 hover:bg-accent disabled:opacity-64", phone("min-h-14 gap-4 px-3 active:bg-accent"), focusRing)}
              role="radio"
              disabled={off().has(value()) && value() !== props.data.runtimeMode()}
              ref={(view: ViewRef) => {
                if (value() === props.data.runtimeMode()) queueMicrotask(() => view.focus());
              }}
              accessibilityLabel={runtimeModes[value()].label}
              accessibilityState={{ checked: value() === props.data.runtimeMode() }}
              onPress={() => change(value())}
            >
              <Icon name={runtimeModes[value()].icon} />
              <View class="min-w-0 flex-1">
                <Text class="text-sm text-popover-foreground">{runtimeModes[value()].label}</Text>
                <Text class="text-xs text-muted-foreground">{off().get(value()) ?? runtimeModes[value()].description}</Text>
              </View>
              <If when={value() === props.data.runtimeMode()}><Icon name="check" size="sm" tone="foreground" /></If>
            </Press>
          )}
        </Each>
      </View>
    </Popover>
  );
}

const tone = (percent: number) => (percent >= 90 ? "destructive" : percent >= 80 ? "warning" : "primary");
const iconTone = (percent: number): IconTone => (percent >= 90 ? "destructive" : percent >= 80 ? "warning" : "muted");

function LimitLine(props: { limit: UsageWindow }) {
  const percent = () => Math.round(props.limit.usedPercent);
  return (
    <View class="gap-1">
      <View class="flex-row items-center justify-between gap-3">
        <Text class="text-xs text-popover-foreground">{props.limit.label}</Text>
        <Text class="text-xs text-muted-foreground">
          {props.limit.resetsAt ? `${percent()}%, resets ${untilText(props.limit.resetsAt, Date.now())}` : `${percent()}% used`}
        </Text>
      </View>
      <Progress accessibilityLabel={props.limit.label} value={percent()} tone={tone(percent())} />
    </View>
  );
}

/** How full the conversation is, and the limits of the account it runs on. */
export function UsageMeter(props: { data: Composing }) {
  const context = () => props.data.context();
  const percent = () => {
    const used = context();
    return used?.maxTokens ? Math.min(100, Math.round((used.usedTokens / used.maxTokens) * 100)) : null;
  };
  const limits = () => instanceOf(props.data.providers(), props.data.selection())?.limits ?? [];
  const nearest = () => limits().reduce((most, limit) => Math.max(most, limit.usedPercent), 0);
  const worst = () => Math.max(percent() ?? 0, nearest());
  const open = signal(false);
  registerCommands([{ id: "composer.usage", title: "Show usage limits", icon: "gauge", enabled: () => limits().length > 0, run: () => open.set(true) }], hasKeys(props.data));
  const summary = () => (percent() !== null ? `Context ${percent()}% full` : context() ? `Context: ${tokenText(context()!.usedTokens)} tokens` : "Usage limits");
  return (
    <If when={context() !== null || limits().length > 0}>
      <Popover
        open={open()}
        onOpenChange={open.set}
        placement="top"
        align="end"
        width="md"
        trigger={
          <Button variant="ghost-muted" size={onPhone() ? "icon-sm" : "sm"} accessibilityLabel={summary()} hint={summary()} testID="usage">
            <Icon name="gauge" tone={iconTone(worst())} />
            <If when={!onPhone() && percent() !== null}><Text class="text-xs text-muted-foreground">{`${percent()}%`}</Text></If>
          </Button>
        }
      >
        <View class="gap-3">
          <If when={context()}>
            {(used) => (
              <View class="gap-1">
                <View class="flex-row items-center justify-between gap-3">
                  <Text class="text-xs text-popover-foreground">Context</Text>
                  <Text class="text-xs text-muted-foreground">
                    {used().maxTokens ? `${tokenText(used().usedTokens)} of ${tokenText(used().maxTokens!)} tokens` : `${tokenText(used().usedTokens)} tokens`}
                  </Text>
                </View>
                <If when={percent() !== null}><Progress accessibilityLabel="Context" value={percent() ?? 0} tone={tone(percent() ?? 0)} /></If>
              </View>
            )}
          </If>
          <Each of={limits()} key={(limit) => limit.id}>
            {(limit) => <LimitLine limit={limit()} />}
          </Each>
        </View>
      </Popover>
    </If>
  );
}

/** The round button at the end: send, queue, steer, save, or go on. */
export function RoundButton(props: {
  icon: IconName;
  label: string;
  hint: string;
  keys?: string;
  disabled: boolean;
  busy?: boolean;
  onPress: (modified: boolean) => void;
}) {
  return (
    // A view: a button does not tell the modifiers of a press.
    <View
      class={cx("size-8 shrink-0 items-center justify-center rounded-full bg-primary", phone("size-10"), props.disabled ? "opacity-40" : cx("hover:bg-primary/90", press), focusRing)}
      role="button"
      accessibilityLabel={props.label}
      accessibilityState={{ disabled: props.disabled, busy: props.busy }}
      focusable={!props.disabled}
      tooltip={tooltip(props.hint, props.keys, "top")}
      testID="send"
      onPress={(event) => {
        if (!props.disabled) props.onPress(event.modifiers.control || event.modifiers.platform);
      }}
      onLongPress={onPhone() ? () => {
        if (props.disabled) return;
        Haptics.impact("light");
        props.onPress(true);
      } : undefined}
    >
      <If when={props.busy} else={<Icon name={props.icon} tone="primary-foreground" />}><Spinner size="sm" tone="primary-foreground" /></If>
    </View>
  );
}

/** Stops the turn. It asks once; after ten seconds without effect it can ask again. */
export function StopButton(props: { stopping: boolean; disabled: boolean; onPress: () => void }) {
  return (
    <Press
      class={cx("size-8 shrink-0 items-center justify-center rounded-full", phone("size-10"), "bg-destructive hover:bg-destructive/90 disabled:opacity-64", press, focusRing)}
      disabled={props.disabled}
      accessibilityLabel={props.stopping ? "Stopping" : "Stop"}
      tooltip={tooltip(props.stopping ? "Stopping…" : "Stop the agent", shortcutFor("thread.stop"), "top")}
      testID="stop"
      onPress={props.onPress}
    >
      <View class="size-3 rounded-xs bg-white" />
    </Press>
  );
}
