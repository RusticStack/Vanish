// The row under the text: what goes with the message and the button that sends it.
import { effect, Picker, signal, Text, untracked, View, type ViewRef } from "nsh";
import { Button as Press } from "nsh/base";
import { FileDialog } from "nsh/desktop";
import { Haptics } from "nsh/mobile";
import { OtherApps } from "vanish-native";
import { Button, cx, focusRing, Icon, Menu, onPhone, phone, Popover, press, Progress, ScrollArea, Spinner, Switch, toast, tooltip, type IconName, type IconTone } from "../../ui";
import { attempt, registerCommands, shortcutFor } from "../../shell/api";
import type { Composing, ContextPart, NewFile, RuntimeMode, UsageWindow } from "./data";
import { tokenText, untilText } from "./logic";
import { allowsMore, instanceOf, interactionModes, runtimeModes } from "./modes";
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

export function AttachButton(props: { data: Composing; ref: (view: ViewRef) => void; onFiles: (files: readonly NewFile[]) => void; onSecret: (() => void) | null; onClosed: () => void }) {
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
  registerCommands([{ id: "composer.attach", title: "Attach files", icon: "paperclip", run: files }], hasKeys(props.data));
  if (onPhone()) {
    return (
      <Menu
        items={[
          { label: "Photos", icon: "image", onSelect: () => void pick(pickPhotos, "Could not open the photos") },
          { label: "Camera", icon: "camera", onSelect: () => void pick(takePhoto, "Could not open the camera") },
          { label: "Files", icon: "file", onSelect: files },
          props.onSecret && { label: "Secret", icon: "key-round", onSelect: props.onSecret },
        ]}
        trigger={<Button ref={props.ref} variant="ghost-muted" size="icon-sm" icon="paperclip" accessibilityLabel="Attach" />}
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
      trigger={<Button ref={props.ref} variant="ghost-muted" size="icon-sm" icon="paperclip" accessibilityLabel="Attach" hint={props.onSecret ? "Attach files, a folder or a secret" : "Attach files or a folder"} />}
    />
  );
}

/** What the modes are of, when not of the chat's next messages. */
export type OtherMessage = Pick<Composing, "selection" | "runtimeMode" | "interactionMode" | "setRuntimeMode" | "setInteractionMode">;
interface ModesProps {
  data: Composing;
  message: OtherMessage | null;
}
const chosenOf = (props: ModesProps) => props.message ?? props.data;

const offersPlan = (props: ModesProps) => instanceOf(props.data.providers(), chosenOf(props).selection())?.supportsPlan ?? false;
const isPlanning = (props: ModesProps) => chosenOf(props).interactionMode() === "plan";
const switchPlan = (props: ModesProps) =>
  void attempt("Could not change the mode", untracked(() => chosenOf(props).setInteractionMode(isPlanning(props) ? "default" : "plan")));

/** Whether the agent works or only plans. */
export function PlanSwitch(props: ModesProps & { words: boolean }) {
  const planning = () => isPlanning(props);
  const offered = () => offersPlan(props);
  const change = () => switchPlan(props);
  registerCommands([{ id: "composer.plan", title: "Switch between build and plan", icon: "list-todo", enabled: offered, run: change }], hasKeys(props.data));
  return (
    <If when={offered()}>
      <Button
        variant="ghost-muted"
        size={props.words ? "sm" : "icon-sm"}
        icon={planning() ? "list-todo" : "hammer"}
        label={props.words ? interactionModes[planning() ? "plan" : "default"] : undefined}
        selected={planning()}
        accessibilityLabel={planning() ? "Mode: plan" : "Mode: build"}
        hint={planning() ? "The agent plans and changes nothing. Press to build." : "The agent does the work. Press to plan first."}
        onPress={change}
      />
    </If>
  );
}

/** What the agent may do without asking, to choose from. `open`: it is on screen. */
function Permissions(props: ModesProps & { open: boolean; focused: boolean; onDone: () => void }) {
  const chosen = () => chosenOf(props).runtimeMode();
  const offered = (): readonly RuntimeMode[] => instanceOf(props.data.providers(), chosenOf(props).selection())?.runtimeModes ?? [];
  /** What the user's own settings of the agent turn off, asked again each time the list opens. */
  const off = signal<ReadonlyMap<RuntimeMode, string>>(new Map());
  effect(() => {
    if (!props.open) return;
    // The server refuses such a mode too: without an answer it is only not said beforehand.
    void props.data.modeLimits().then((limits) => off.set(new Map(limits.map(({ mode, why }) => [mode, why]))), () => off.set(new Map()));
  });
  const whyNot = (mode: RuntimeMode) => off().get(mode) ?? (props.message && allowsMore(mode, props.data.runtimeMode()) ? "Give the chat these permissions first." : undefined);
  return (
    <View role="radiogroup" accessibilityLabel="Permissions">
      <Text class="px-2 py-1.5 text-xs font-medium text-muted-foreground">Permissions</Text>
      <Each of={offered()} key={(value) => value}>
        {(value) => (
          <Press
            class={cx("flex-row items-center gap-2.5 rounded-md px-2 py-1.5 hover:bg-accent disabled:opacity-64", phone("min-h-14 gap-4 px-3 active:bg-accent"), focusRing)}
            role="radio"
            disabled={whyNot(value()) !== undefined && value() !== chosen()}
            ref={(view: ViewRef) => {
              if (props.focused && value() === chosen()) queueMicrotask(() => view.focus());
            }}
            accessibilityLabel={runtimeModes[value()].label}
            accessibilityState={{ checked: value() === chosen() }}
            onPress={() => {
              void attempt("Could not change the permissions", chosenOf(props).setRuntimeMode(value()));
              props.onDone();
            }}
          >
            <Icon name={runtimeModes[value()].icon} />
            <View class="min-w-0 flex-1">
              <Text class="text-sm text-popover-foreground">{runtimeModes[value()].label}</Text>
              <Text class="text-xs text-muted-foreground">{whyNot(value()) ?? runtimeModes[value()].description}</Text>
            </View>
            <If when={value() === chosen()}><Icon name="check" size="sm" tone="foreground" /></If>
          </Press>
        )}
      </Each>
    </View>
  );
}

const ROOMY = "p-2";

export function PermissionMenu(props: ModesProps & { size: "sm" | "xs"; words: boolean; onClosed: () => void }) {
  const open = signal(false);
  const mode = () => runtimeModes[chosenOf(props).runtimeMode()];
  registerCommands([{ id: "composer.mode", title: "Choose permissions", icon: "shield", run: () => open.update((on) => !on) }], hasKeys(props.data));
  const change = (on: boolean) => {
    open.set(on);
    if (!on) props.onClosed();
  };
  return (
    <Popover
      open={open()}
      onOpenChange={change}
      placement="top"
      align="end"
      padding="none"
      class={onPhone() ? ROOMY : "w-80 p-1"}
      trigger={
        <Button
          variant="ghost-muted"
          size={props.words ? props.size : "icon-sm"}
          icon={mode().icon}
          label={props.words ? mode().label : undefined}
          accessibilityLabel={`Permissions: ${mode().label}`}
          hint={`Permissions: ${mode().label}`}
          keys={shortcutFor("composer.mode")}
          expanded={open()}
          testID="permissions"
        />
      }
    >
      <Permissions data={props.data} message={props.message} open={open()} focused onDone={() => change(false)} />
    </Popover>
  );
}

/** Where the footer has no room for them: the mode, the permissions and, in `usage`, the meter in one menu. */
export function MoreMenu(props: ModesProps & { plan: boolean; permissions: boolean; usage: boolean; onClosed: () => void }) {
  const open = signal(false);
  const planning = () => isPlanning(props);
  const plan = () => props.plan && offersPlan(props);
  const change = (on: boolean) => {
    open.set(on);
    if (!on) props.onClosed();
  };
  const toggle = () => change(!untracked(open));
  registerCommands([
    { id: "composer.plan", title: "Switch between build and plan", icon: "list-todo", enabled: plan, run: () => switchPlan(props) },
    { id: "composer.mode", title: "Choose permissions", icon: "shield", enabled: () => props.permissions, run: toggle },
    { id: "composer.usage", title: "Show context and usage limits", icon: "gauge", enabled: () => props.usage && meterOf(props.data).shown(), run: toggle },
  ], hasKeys(props.data));
  return (
    <Popover
      open={open()}
      onOpenChange={change}
      placement="top"
      align="start"
      padding="none"
      class={onPhone() ? ROOMY : "w-80 p-1"}
      title="More"
      trigger={
        <Button
          variant="ghost-muted"
          size="icon-sm"
          icon={plan() && planning() ? "list-todo" : "ellipsis"}
          accessibilityLabel="More controls"
          hint={[plan() && interactionModes[planning() ? "plan" : "default"], props.permissions && runtimeModes[chosenOf(props).runtimeMode()].label, props.usage && meterOf(props.data).summary()].filter(Boolean).join(", ")}
          expanded={open()}
          testID="more"
        />
      }
    >
      <If when={plan()}>
        <View class={cx("min-h-9 flex-row items-center gap-2.5 px-2", phone("min-h-14 gap-4 px-3"))}>
          <Icon name="list-todo" />
          <View class="min-w-0 flex-1">
            <Text class="text-sm text-popover-foreground">Plan first</Text>
            <Text class="text-xs text-muted-foreground">The agent plans and changes nothing</Text>
          </View>
          <Switch accessibilityLabel="Plan first" checked={planning()} onChange={() => switchPlan(props)} />
        </View>
      </If>
      <If when={props.permissions}>
        <Permissions data={props.data} message={props.message} open={open()} focused={false} onDone={() => change(false)} />
      </If>
      <If when={props.usage && meterOf(props.data).shown()}>
        <View class="mx-2 my-1 h-px bg-border" />
        <View class="p-2"><Usage data={props.data} open={open()} low /></View>
      </If>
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
function meterOf(data: Composing) {
  const context = () => data.context();
  const percent = () => {
    const used = context();
    return used?.maxTokens ? Math.min(100, Math.round((used.usedTokens / used.maxTokens) * 100)) : null;
  };
  const limits = () => instanceOf(data.providers(), data.selection())?.limits ?? [];
  return {
    context,
    percent,
    limits,
    shown: () => context() !== null || limits().length > 0,
    worst: () => limits().reduce((most, limit) => Math.max(most, limit.usedPercent), percent() ?? 0),
    summary: () => (percent() !== null ? `Context ${percent()}% full` : context() ? `Context: ${tokenText(context()!.usedTokens)} tokens` : "Usage limits"),
  };
}

function PartLine(props: { name: string; tokens: number; within?: boolean }) {
  return (
    <View class={cx("flex-row items-center justify-between gap-3", props.within && "pl-3")}>
      <Text class={cx("min-w-0 flex-1 truncate text-xs", props.within ? "text-muted-foreground" : "text-popover-foreground")}>{props.name}</Text>
      <Text class="text-xs text-muted-foreground">{tokenText(props.tokens)}</Text>
    </View>
  );
}

/** What fills the context. The agent is asked each time the meter opens, and only then. `low`: it shares its place with a menu. */
function ContextParts(props: { data: Composing; open: boolean; low?: boolean }) {
  const parts = signal<readonly ContextPart[]>([]);
  const note = signal<string | null>("Asking the agent what fills it…");
  effect(() => {
    if (!props.open) return;
    void props.data.contextParts().then(
      (found) => {
        parts.set(found ?? []);
        note.set(found ? null : "What fills it is known only while the agent's program runs. It starts with your next message.");
      },
      () => note.set("The agent did not say what fills it."),
    );
  });
  return (
    <>
      <If when={note()}>{(text) => <Text class="text-xs text-muted-foreground">{text()}</Text>}</If>
      <If when={!note()}>
        <ScrollArea class={cx(props.low ? "max-h-28" : "max-h-56", phone(props.low ? "max-h-36" : "max-h-96"))} contentClass="gap-1">
          <Each of={parts()} key={(part) => part.name}>
            {(part) => (
              <>
                <PartLine name={part().name} tokens={part().tokens} />
                <Each of={part().items.map((item, at) => ({ ...item, at }))} key={(item) => item.at}>
                  {(item) => <PartLine within name={item().name} tokens={item().tokens} />}
                </Each>
              </>
            )}
          </Each>
        </ScrollArea>
      </If>
    </>
  );
}

function Usage(props: { data: Composing; open: boolean; low?: boolean }) {
  const { context, percent, limits } = meterOf(props.data);
  return (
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
            <If when={used().tellsParts}><View class="gap-1 pt-1"><ContextParts data={props.data} open={props.open} low={props.low} /></View></If>
          </View>
        )}
      </If>
      <Each of={limits()} key={(limit) => limit.id}>
        {(limit) => <LimitLine limit={limit()} />}
      </Each>
    </View>
  );
}

export function UsageMeter(props: { data: Composing; words: boolean }) {
  const { percent, shown, worst, summary } = meterOf(props.data);
  const open = signal(false);
  registerCommands([{ id: "composer.usage", title: "Show context and usage limits", icon: "gauge", enabled: shown, run: () => open.set(true) }], hasKeys(props.data));
  return (
    <If when={shown()}>
      <Popover
        open={open()}
        onOpenChange={open.set}
        placement="top"
        align="end"
        width="md"
        trigger={
          <Button variant="ghost-muted" size={props.words ? "sm" : "icon-sm"} accessibilityLabel={summary()} hint={summary()}>
            <Icon name="gauge" tone={iconTone(worst())} />
            <If when={props.words && percent() !== null}><Text class="text-xs text-muted-foreground">{`${percent()}%`}</Text></If>
          </Button>
        }
      >
        <Usage data={props.data} open={open()} />
      </Popover>
    </If>
  );
}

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
        if (!props.disabled) props.onPress(event.modifiers.control);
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
