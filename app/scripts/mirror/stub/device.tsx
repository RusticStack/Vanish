// Devices that are not there, as `src/device/sample.rs` has them with invented data: they do what they are told at
// once, and some addresses do something else.
import { effect, Image, signal, untracked, View } from "nsh";
import picture from "./device-screen.jpeg";

export type DeviceKind = "emulator" | "phone";
export type DevicePhase = "stopped" | "starting" | "ready" | "stopping" | "unauthorized" | "offline" | "noPermission";
export interface DeviceTrouble { message: string; details?: string | null }
export interface Device { id: string; kind: DeviceKind; name: string; version?: string | null; phase: DevicePhase; trouble?: DeviceTrouble | null }
export interface DeviceList {
  ready: boolean; error?: string | null; enabled: boolean; agents: boolean; listed: boolean; sdk?: string | null; adb: boolean; emulator: boolean;
  trouble?: DeviceTrouble | null; devices: Device[]; shown: string[];
}
export interface DeviceOpened { device: string; byAgent: boolean }
export type DeviceTheme = "light" | "dark";
export type DeviceText = "small" | "default" | "large" | "extraLarge";
export type DeviceTurn = "portrait" | "landscapeLeft" | "portraitUpsideDown" | "landscapeRight";
export type DeviceRight = "camera" | "microphone" | "photos" | "contacts" | "calendar" | "location" | "notifications" | "motion";
export interface DeviceFacts { theme?: DeviceTheme | null; text?: DeviceText | null; reduceMotion?: boolean | null; network?: boolean | null; app?: string | null }
export interface DevicePlace { latitude: number; longitude: number }
export interface DeviceGrant { app: string; right: DeviceRight; allow: boolean }
export interface DeviceChange {
  theme?: DeviceTheme | null; text?: DeviceText | null; turn?: DeviceTurn | null; reduceMotion?: boolean | null; network?: boolean | null;
  place?: DevicePlace | null; grant?: DeviceGrant | null; url?: string | null; start?: string | null; end?: string | null;
}
export interface DevicePart { kind: string; label?: string | null; id?: string | null; traits: string[]; x: number; y: number; width: number; height: number }
export interface DeviceParts { parts: DevicePart[]; cut: boolean }
export type DeviceLink = "connecting" | "live" | "gone" | "unavailable";
export interface DeviceScreenState { link: DeviceLink; message?: string | null; drawn: boolean; late: boolean; ratio?: number | null }
export type DeviceButton = "home" | "back" | "recents" | "power" | "volumeUp" | "volumeDown";
export interface DeviceScreenViewRef { focus(): void; press(button: DeviceButton): void; retry(): void }

interface State { enabled: boolean; agents: boolean; sdk: string | null; adb: boolean; emulator: boolean; trouble: DeviceTrouble | null; devices: Device[]; sessions: { thread: string; device: string }[] }
let state: State = {
  enabled: false,
  agents: false,
  sdk: "/home/ada/Android/Sdk",
  adb: true,
  emulator: true,
  trouble: null,
  devices: [
    { id: "Pixel_9", kind: "emulator", name: "Pixel 9", version: "Android 16", phase: "ready" },
    { id: "Tablet", kind: "emulator", name: "Tablet", version: "Android 15", phase: "stopped" },
    { id: "R5CX10ABCDE", kind: "phone", name: "Galaxy S24", version: "Android 16", phase: "ready" },
    { id: "2B031JEGR04", kind: "phone", name: "2B031JEGR04", phase: "unauthorized" },
  ],
  sessions: [],
};
let facts: DeviceFacts = { theme: "light", text: "default", reduceMotion: false, network: true, app: "com.example.harbor" };
const listeners = new Set<{ thread: string; hear: (opened: DeviceOpened[]) => void }>();
const change = (next: Partial<State>, opened?: DeviceOpened & { thread: string }) => {
  state = { ...state, ...next };
  for (const { thread, hear } of [...listeners]) queueMicrotask(() => hear(opened?.thread === thread ? [{ device: opened.device, byAgent: opened.byAgent }] : []));
};
const phase = (id: string, phase: DevicePhase) => state.devices.map((device) => (device.id === id ? { ...device, phase } : device));
function show(thread: string, device: string, byAgent: boolean) {
  const stopped = state.devices.some((held) => held.id === device && held.phase === "stopped");
  const known = state.sessions.some((held) => held.thread === thread && held.device === device);
  change({ devices: stopped ? phase(device, "ready") : state.devices, sessions: known ? state.sessions : [...state.sessions, { thread, device }] }, { thread, device, byAgent });
}

export class Devices {
  constructor(_server: string, private thread: string | null = null) {}
  now(): DeviceList {
    const { sessions, ...rest } = state;
    return { ...rest, ready: true, listed: true, shown: sessions.filter((session) => session.thread === this.thread).map((session) => session.device) };
  }
  onChange(hear: (opened: DeviceOpened[]) => void) {
    const listener = { thread: this.thread ?? "", hear };
    listeners.add(listener);
    return () => listeners.delete(listener);
  }
  async refresh(): Promise<void> {
    change({ enabled: true });
  }
  async turnOn(agents: boolean): Promise<void> {
    change({ enabled: true, agents });
  }
  async open(device: string): Promise<void> {
    show(this.thread ?? "", device, false);
  }
  async close(device: string): Promise<void> {
    change({ sessions: state.sessions.filter((session) => session.thread !== this.thread || session.device !== device) });
  }
  async shutDown(device: string): Promise<void> {
    change({ devices: phase(device, "stopped"), sessions: state.sessions.filter((session) => session.device !== device) });
  }
  async facts(_device: string): Promise<DeviceFacts> {
    return facts;
  }
  async change(_device: string, next: DeviceChange): Promise<DeviceFacts> {
    if (next.url === "agent") show(this.thread ?? "", "Tablet", true);
    if (next.url === "none") change({ devices: [], sessions: [] });
    if (next.url === "bare") change({ devices: [], sessions: [], sdk: null, adb: false, emulator: false, trouble: { message: "Android SDK was not found. Install it with Android Studio or set ANDROID_HOME to your SDK directory." } });
    if (next.url === "broken") change({ trouble: { message: "Could not read the devices.", details: "cannot connect to daemon" } });
    facts = { theme: next.theme ?? facts.theme, text: next.text ?? facts.text, reduceMotion: next.reduceMotion ?? facts.reduceMotion, network: next.network ?? facts.network, app: next.start ?? facts.app };
    return facts;
  }
  async parts(_device: string): Promise<DeviceParts> {
    const part = (kind: string, label: string, id: string, y: number, height: number): DevicePart => ({ kind, label, id, traits: ["clickable"], x: 0.05, y, width: 0.9, height });
    return { parts: [part("TextView", "Berth 1", "berth_1", 0.2, 0.1), part("TextView", "Berth 2", "berth_2", 0.32, 0.1), part("Button", "New arrival", "new_arrival", 0.85, 0.08)], cut: false };
  }
  async screenshot(_device: string): Promise<Uint8Array> {
    return new Uint8Array([0]);
  }
}

export function DeviceScreenView(props: { class?: string; ref?: (view: DeviceScreenViewRef) => void; server?: string; device?: string; name?: string; onState?: (state: DeviceScreenState) => void; onLeave?: () => void }) {
  const now = signal<DeviceScreenState>({ link: "live", drawn: true, late: false, ratio: 9 / 20 });
  let box: { focus(): void } | null = null;
  effect(() => {
    const state = now();
    queueMicrotask(() => props.onState?.(state));
  });
  untracked(() => props.ref)?.({ focus: () => box?.focus(), press() {}, retry: () => now.set({ link: "live", drawn: true, late: false, ratio: 9 / 20 }) });
  return (
    <View class={props.class} focusable ref={(view) => void (box = view)} accessibilityLabel={`Screen of ${props.name}`}>
      <Image src={picture} accessibilityLabel="Picture of the screen" class="absolute inset-0 size-full object-contain" />
    </View>
  );
}
