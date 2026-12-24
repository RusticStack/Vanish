// What is read and changed on a device beside its screen: the app in front, settings, the place, permissions,
// and the elements of the screen.
import { signal, Text, untracked, View, type JSX } from "nsh";
import type { Device, DeviceChange, DeviceFacts, DevicePart, DevicePlace, DeviceRight, DeviceText } from "vanish-native";
import { Button, Input, ScrollArea, SectionHeader, Select, Skeleton, Switch, tooltip } from "../../ui";
import { textSizes } from "./rail";

const places: readonly { value: string; label: string; place: DevicePlace }[] = [
  { value: "san-francisco", label: "San Francisco", place: { latitude: 37.7749, longitude: -122.4194 } },
  { value: "new-york", label: "New York", place: { latitude: 40.7128, longitude: -74.006 } },
  { value: "london", label: "London", place: { latitude: 51.5074, longitude: -0.1278 } },
  { value: "stockholm", label: "Stockholm", place: { latitude: 59.3293, longitude: 18.0686 } },
  { value: "tokyo", label: "Tokyo", place: { latitude: 35.6762, longitude: 139.6503 } },
];

const rights: readonly { right: DeviceRight; label: string }[] = [
  { right: "camera", label: "Camera" },
  { right: "microphone", label: "Microphone" },
  { right: "photos", label: "Photos" },
  { right: "contacts", label: "Contacts" },
  { right: "calendar", label: "Calendar" },
  { right: "location", label: "Location" },
  { right: "notifications", label: "Notifications" },
  { right: "motion", label: "Physical activity" },
];

/** "37.7749, -122.4194" as a place on the earth. */
export function placeOf(text: string): DevicePlace | null {
  const parts = text.split(",").map((part) => part.trim());
  const [latitude, longitude] = parts.map(Number);
  if (parts.length !== 2 || parts.includes("") || latitude === undefined || longitude === undefined) return null;
  return Math.abs(latitude) <= 90 && Math.abs(longitude) <= 180 ? { latitude, longitude } : null;
}

const Line = (props: { label: string; children: JSX.Element }) => (
  <View class="min-h-8 flex-row items-center gap-2 px-2">
    <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{props.label}</Text>
    {props.children}
  </View>
);

const Hint = (props: { children: string }) => <Text class="px-2 text-xs text-muted-foreground">{props.children}</Text>;

/** A field that does something with its text on Enter or with its button, and is empty again when it worked. */
function Ask(props: { label: string; placeholder: string; button: string; wrong?: (text: string) => string | null; onSubmit: (text: string) => Promise<boolean> }) {
  const text = signal("");
  const busy = signal(false);
  const wrong = signal<string | null>(null);
  const submit = async () => {
    const now = untracked(text).trim();
    if (!now || untracked(busy)) return;
    wrong.set(props.wrong?.(now) ?? null);
    if (untracked(wrong)) return;
    busy.set(true);
    if (await props.onSubmit(now)) text.set("");
    busy.set(false);
  };
  return (
    <View class="gap-1 px-2">
      <View class="flex-row items-center gap-1">
        <Input
          class="min-w-0 flex-1"
          size="compact"
          accessibilityLabel={props.label}
          placeholder={props.placeholder}
          invalid={wrong() !== null}
          keepsFocus
          value={text()}
          onChange={(next) => {
            text.set(next);
            wrong.set(null);
          }}
          onSubmit={() => void submit()}
        />
        <Button variant="outline" size="compact" label={props.button} accessibilityLabel={props.label} loading={busy()} disabled={text().trim() === ""} onPress={() => void submit()} />
      </View>
      <If when={wrong()}>{(why) => <Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">{why()}</Text>}</If>
    </View>
  );
}

const nameOf = (part: DevicePart) => part.label || part.id || part.kind;

/** The boxes over the screen: a press tells more about one. */
export function Parts(props: { parts: readonly DevicePart[]; chosen: DevicePart | null; onChoose: (part: DevicePart) => void }) {
  // The small ones lie on top of what they are part of.
  const sorted = () => [...props.parts].sort((a, b) => b.width * b.height - a.width * a.height);
  return (
    <View class="absolute inset-0 pointer-events-box-none" role="group" accessibilityLabel="Elements of the screen">
      <Each of={sorted()}>
        {(part) => (
          <View
            class={`absolute rounded-xs border ${props.chosen === part() ? "border-primary bg-primary/16" : "border-primary/64 hover:bg-primary/8"}`}
            style={{ left: `${part().x * 100}%`, top: `${part().y * 100}%`, width: `${part().width * 100}%`, height: `${part().height * 100}%` }}
            role="button"
            accessibilityLabel={`${part().kind}: ${nameOf(part())}`}
            tooltip={tooltip(nameOf(part()))}
            onPress={() => props.onChoose(part())}
          />
        )}
      </Each>
    </View>
  );
}

/** The elements of the screen as they were read last. */
export interface Elements {
  shown: boolean;
  busy: boolean;
  parts: readonly DevicePart[];
  cut: boolean;
  chosen: DevicePart | null;
}

function Chosen(props: { part: DevicePart }) {
  const rows = () =>
    [
      ["Kind", props.part.kind],
      ["Text", props.part.label],
      ["Id", props.part.id],
      ["Traits", props.part.traits.join(", ")],
    ].filter((row): row is [string, string] => Boolean(row[1]));
  return (
    <View class="mx-2 gap-1 rounded-md border border-border bg-card p-2" selectable accessibilityLiveRegion="polite">
      <Each of={rows()} key={([name]) => name}>
        {(row) => (
          <View class="flex-row gap-2">
            <Text class="w-10 text-xs text-muted-foreground">{row()[0]}</Text>
            <Text class="min-w-0 flex-1 text-xs text-foreground">{row()[1]}</Text>
          </View>
        )}
      </Each>
    </View>
  );
}

function AppInFront(props: { app: string | null; onChange: (change: DeviceChange) => Promise<boolean> }) {
  return (
    <If when={props.app} else={<Hint>The device does not tell which app is in front.</Hint>}>
      {(app) => (
        <View class="flex-row items-center gap-1 px-2">
          <View class="min-w-0 flex-1" selectable>
            <Text class="truncate text-sm text-foreground">{app()}</Text>
          </View>
          <Button variant="ghost" size="icon-xs" icon="rotate-ccw" accessibilityLabel={`Restart ${app()}`} hint="Restart the app" onPress={() => void props.onChange({ end: app(), start: app() })} />
          <Button variant="ghost" size="icon-xs" icon="circle-stop" accessibilityLabel={`Stop ${app()}`} hint="Stop the app" onPress={() => void props.onChange({ end: app() })} />
        </View>
      )}
    </If>
  );
}

function Permissions(props: { app: string; onChange: (change: DeviceChange) => Promise<boolean> }) {
  // What was set here: a device is not asked what it allows already.
  const set = signal<Readonly<Record<string, boolean>>>({});
  const now = (right: DeviceRight) => set()[`${props.app} ${right}`];
  const grant = async (right: DeviceRight, allow: boolean) => {
    const app = props.app;
    if (await props.onChange({ grant: { app, right, allow } })) set.set({ ...untracked(set), [`${app} ${right}`]: allow });
  };
  return (
    <>
      <Hint>{`For ${props.app}`}</Hint>
      {rights.map(({ right, label }) => (
        <Line label={label}>
          <View class="flex-row items-center gap-1">
            <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
              {now(right) === undefined ? "" : now(right) ? "Allowed" : "Revoked"}
            </Text>
            <Button variant="outline" size="xs" label="Allow" accessibilityLabel={`Allow ${label}`} onPress={() => void grant(right, true)} />
            <Button variant="ghost-muted" size="xs" label="Revoke" accessibilityLabel={`Revoke ${label}`} onPress={() => void grant(right, false)} />
          </View>
        </Line>
      ))}
    </>
  );
}

export function Tools(props: {
  device: Device;
  facts: DeviceFacts | null;
  /** Why the facts are not there. */
  error: string | null;
  reading: boolean;
  onRead: () => void;
  onChange: (change: DeviceChange) => Promise<boolean>;
  elements: Elements;
  /** Reads them, or with false takes the boxes away. */
  onElements: (shown: boolean) => void;
  onClose: () => void;
}) {
  const change = (change: DeviceChange) => void props.onChange(change);
  const place = signal<string | null>(null);
  const found = () => (props.elements.parts.length === 1 ? "1 element" : `${props.elements.parts.length} elements`);
  return (
    <View class="h-full w-72 border-l border-border bg-background" role="region" accessibilityLabel="Device tools">
      <View class="h-10 flex-row items-center gap-1 border-b border-border pl-3 pr-1">
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground" role="header">
          Device tools
        </Text>
        <Button variant="ghost" size="icon-xs" icon="refresh-cw" accessibilityLabel="Read the device again" hint="Read again" loading={props.reading} onPress={() => props.onRead()} />
        <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close device tools" hint="Close" onPress={() => props.onClose()} />
      </View>
      <ScrollArea contentClass="gap-3 px-1 pb-4 pt-1">
        <If when={props.error}>
          {(error) => (
            <View class="gap-2 px-2 pt-2" role="alert">
              <Text class="text-xs text-destructive-foreground">{error()}</Text>
              <Button class="self-start" variant="outline" size="xs" label="Try again" onPress={() => props.onRead()} />
            </View>
          )}
        </If>
        <If when={!props.facts && !props.error}>
          <View class="gap-2 px-2 pt-2" accessible accessibilityLabel="Reading the device">
            <Skeleton class="h-6" />
            <Skeleton class="h-6" />
            <Skeleton class="h-6" />
          </View>
        </If>
        <If when={props.facts}>
          {(facts) => (
            <>
              <View class="gap-1">
                <SectionHeader label="App" />
                <AppInFront app={facts().app ?? null} onChange={props.onChange} />
                <Ask label="Open a link on the device" placeholder="https://… or myapp://…" button="Open" onSubmit={(url) => props.onChange({ url })} />
                <Ask label="Start an app by its package" placeholder="com.example.app" button="Start" onSubmit={(start) => props.onChange({ start })} />
              </View>
              <View class="gap-1">
                <SectionHeader label="Settings" />
                <If when={facts().theme}>
                  {(theme) => (
                    <Line label="Dark mode">
                      <Switch size="sm" accessibilityLabel="Dark mode" checked={theme() === "dark"} onChange={(on) => change({ theme: on ? "dark" : "light" })} />
                    </Line>
                  )}
                </If>
                <If when={facts().text}>
                  {(text) => (
                    <Line label="Text size">
                      <Select size="xs" accessibilityLabel="Text size" options={textSizes} value={text()} onChange={(value) => change({ text: value as DeviceText })} />
                    </Line>
                  )}
                </If>
                <Line label="Reduce motion">
                  <Switch size="sm" accessibilityLabel="Reduce motion" checked={facts().reduceMotion === true} onChange={(on) => change({ reduceMotion: on })} />
                </Line>
                <Line label="Wi-Fi and mobile data">
                  <Switch size="sm" accessibilityLabel="Wi-Fi and mobile data" checked={facts().network !== false} onChange={(on) => change({ network: on })} />
                </Line>
              </View>
            </>
          )}
        </If>
        <View class="gap-1">
          <SectionHeader label="Accessibility" />
          <Line label="Show the elements of the screen">
            <Switch size="sm" accessibilityLabel="Show the elements of the screen" checked={props.elements.shown} disabled={props.elements.busy} onChange={(on) => props.onElements(on)} />
          </Line>
          <If when={props.elements.shown}>
            <View class="flex-row items-center gap-2 px-2">
              <Text class="min-w-0 flex-1 text-xs text-muted-foreground" accessibilityLiveRegion="polite">
                {props.elements.busy ? "Reading the screen…" : `${found()}${props.elements.cut ? ", the others are left out" : ""}. The boxes stay where they are when the screen changes.`}
              </Text>
              <Button variant="outline" size="xs" label="Read again" loading={props.elements.busy} onPress={() => props.onElements(true)} />
            </View>
          </If>
          <If when={props.elements.shown ? props.elements.chosen : null}>{(part) => <Chosen part={part()} />}</If>
        </View>
        <If when={props.device.kind === "emulator"}>
          <View class="gap-1">
            <SectionHeader label="Location" />
            <View class="px-2">
              <Select
                size="compact"
                accessibilityLabel="Place the device is at"
                placeholder="Choose a city"
                options={places}
                value={place()}
                onChange={(value) => {
                  place.set(value);
                  change({ place: places.find((item) => item.value === value)!.place });
                }}
              />
            </View>
            <Ask
              label="Set the location"
              placeholder="Latitude, longitude"
              button="Set"
              wrong={(text) => (placeOf(text) ? null : "Enter two numbers, such as 52.52, 13.405.")}
              onSubmit={(text) => {
                place.set(null);
                return props.onChange({ place: placeOf(text) });
              }}
            />
          </View>
        </If>
        <If when={props.facts?.app}>
          {(app) => (
            <View class="gap-1">
              <SectionHeader label="Permissions" />
              <Permissions app={app()} onChange={props.onChange} />
            </View>
          )}
        </If>
      </ScrollArea>
    </View>
  );
}
