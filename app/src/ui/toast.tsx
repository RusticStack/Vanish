import { signal, Text, View } from "nsh";
import { Toast as Base, ToastManager, ToastStack } from "nsh/base";
import { Button } from "./button";
import { cx, popupSurface } from "./cx";
import { onPhone } from "./form";
import { Icon, type IconName, type IconTone } from "./icon";
import { useOwnWindow, windowInFront } from "./own-window";

export type ToastType = "default" | "info" | "success" | "warning" | "error";

export interface ToastOptions {
  /** A toast with the same id takes its place. */
  id?: string;
  type?: ToastType;
  title: string;
  description?: string;
  /** Milliseconds; 0 keeps it until dismissed. Default 5000, errors stay. */
  timeout?: number;
  actions?: { label: string; onPress: () => void }[];
  /** The user closed it, or pressed one of its actions. */
  onDismiss?: () => void;
}

const manager = new ToastManager();
const details = new Map<string, ToastOptions & { window: string }>();
// Bumped whenever the manager's contents change, which itself is not reactive.
const version = signal(0);
let paused = false;
let timer: number | null = null;
let serial = 0;
// The newest few show; a burst beyond this drops its oldest.
const LIMIT = 20;

function tick() {
  const advance = manager.advance(paused);
  for (const entry of advance.removed) details.delete(entry.id);
  if (!advance.changed) return;
  version.update((n) => n + 1);
  if (timer !== null && manager.entries().every(({ id, status }) => status === "present" && details.get(id)?.timeout === 0)) {
    clearInterval(timer);
    timer = null;
  }
}

/** Shows a short notice in the corner; returns its id. */
export function toast(options: ToastOptions): string {
  const id = options.id ?? `toast-${++serial}`;
  const timeout = options.timeout ?? (options.type === "error" ? 0 : 5000);
  details.set(id, { ...options, timeout, window: windowInFront() });
  manager.push(id, null, { timeout: timeout === 0 ? null : timeout });
  const entries = manager.entries();
  if (entries.length > LIMIT) manager.dismiss(entries[0]!.id);
  version.update((n) => n + 1);
  timer ??= setInterval(tick, 100);
  return id;
}

export function dismissToast(id: string) {
  if (!manager.dismiss(id)) return;
  version.update((n) => n + 1);
  timer ??= setInterval(tick, 100);
}

function dismissedByUser(id: string) {
  details.get(id)?.onDismiss?.();
  dismissToast(id);
}

const marks: Record<Exclude<ToastType, "default">, { icon: IconName; tone: IconTone }> = {
  info: { icon: "info", tone: "info" },
  success: { icon: "circle-check", tone: "success" },
  warning: { icon: "triangle-alert", tone: "warning" },
  error: { icon: "circle-alert", tone: "destructive" },
};

const place = onPhone()
  ? { box: "left-3 right-3 top-0 mt-[calc(env(safe-area-inset-top)+8px)]", width: "w-full", anchor: "topCenter" as const, swipe: "up" as const }
  : { box: "right-3 top-12 w-90", width: "w-90", anchor: "topRight" as const, swipe: "right" as const };

/** Where the notices of its window show. Mounted once in each. */
export function Toaster() {
  const own = useOwnWindow();
  const visible = () => {
    version();
    return manager.visible(5).flatMap((entry) => {
      const options = details.get(entry.id);
      return options && own(options.window) ? [{ entry, options }] : [];
    });
  };
  // Out of the flow: the stack would otherwise take room from the window's content.
  return (
    <View class={cx("absolute", place.box)}>
      <ToastStack
        placement={place.anchor}
        class={place.width}
        // Escape belongs to what has the keyboard. The stack would take it from everything while a notice shows.
        closeOnEscape={false}
        onExpandedChange={(event) => {
          paused = event.expanded;
        }}
      >
        <Each of={visible()} key={(item) => item.entry.id}>
          {(item) => {
            const options = () => item().options;
            const mark = () => {
              const type = options()?.type ?? "default";
              return type === "default" ? null : marks[type];
            };
            return (
              <Base
                transitionStatus={item().entry.status}
                swipeDirection={place.swipe}
                class={cx(popupSurface, place.width, "flex-row items-start gap-3 p-3 transition duration-200 motion-reduce:transition-none")}
                startingClass="opacity-0 -translate-y-2"
                endingClass="opacity-0"
                accessibilityLabel={`${options()?.title ?? ""}. ${options()?.description ?? ""}`}
                role={options()?.type === "error" ? "alert" : "status"}
                onDismissRequest={() => dismissedByUser(item().entry.id)}
              >
                <If when={mark()}>
                  <Icon name={mark()!.icon} tone={mark()!.tone} class="mt-0.5" />
                </If>
                <View class="min-w-0 flex-1 gap-1">
                  <Text class="text-sm font-medium text-popover-foreground">{options()?.title ?? ""}</Text>
                  <If when={options()?.description}>
                    {(description) => (
                      <Text class="text-sm text-muted-foreground line-clamp-4">
                        {description()}
                      </Text>
                    )}
                  </If>
                  <If when={options()?.actions?.length}>
                    <View class="mt-1 flex-row gap-2">
                      <Each of={options()!.actions!} key={(action) => action.label}>
                        {(action) => (
                          <Button
                            size="compact"
                            variant="outline"
                            label={action().label}
                            onPress={() => {
                              const { onPress } = action();
                              dismissedByUser(item().entry.id);
                              onPress();
                            }}
                          />
                        )}
                      </Each>
                    </View>
                  </If>
                </View>
                <Button variant="ghost" size="icon-micro" icon="x" accessibilityLabel="Dismiss" onPress={() => dismissedByUser(item().entry.id)} />
              </Base>
            );
          }}
        </Each>
      </ToastStack>
    </View>
  );
}
