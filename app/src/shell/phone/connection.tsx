// The name of the app, or while a computer is not there, what is going on.
import { cleanup, computed, effect, signal, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { computers } from "../../features/phone/computers";
import { inSample } from "../../features/phone/sample";
import { cx, focusRing, Icon, Spinner } from "../../ui";
import { navigate } from "../navigation";

// A connection that is back sooner is not worth a word.
const PATIENCE = 800;

interface Standing {
  text: string;
  busy: boolean;
}

const standing = computed<Standing | null>(() => {
  if (inSample) return null;
  const { computers: all, way } = computers();
  if (way === "noNetwork") return { text: "This phone is offline", busy: false };
  if (way === "tailscaleOff") return { text: "Tailscale is off", busy: false };
  const away = all.filter((computer) => computer.phase !== "connected");
  if (away.length === 0) return null;
  const who = away.length === 1 ? away[0]!.label : `${away.length} computers`;
  if (away.every((computer) => computer.phase === "failed")) return { text: `${who} is not reached`, busy: false };
  return { text: `Connecting to ${who}`, busy: true };
}, { equals: (a, b) => a?.text === b?.text && a?.busy === b?.busy });

/** What keeps a computer away, once it lasts. */
export function useStanding() {
  const shown = signal<Standing | null>(null);
  effect(() => {
    const now = standing();
    if (!now) return shown.set(null);
    const timer = setTimeout(() => shown.set(now), PATIENCE);
    cleanup(() => clearTimeout(timer));
  });
  return shown;
}

/** Says it, and leads to the computers. */
export function StandingLine(props: { now: Standing }) {
  return (
    <Press
      class={cx("min-h-12 min-w-0 flex-row items-center gap-2 rounded-lg", focusRing)}
      accessibilityLabel={`${props.now.text}. Show computers`}
      onPress={() => navigate({ name: "settings", page: "connections" })}
    >
      <If when={props.now.busy} else={<Icon name="triangle-alert" size="md" tone="warning" />}><Spinner size="md" tone="muted" /></If>
      <Text class="min-w-0 shrink truncate text-base font-medium text-foreground" accessibilityLiveRegion="polite">{props.now.text}</Text>
      <Icon name="chevron-right" size="sm" />
    </Press>
  );
}

export function ConnectionLine() {
  const shown = useStanding();
  return (
    <View class="min-h-12 min-w-0 flex-1 justify-center">
      <If
        when={shown()}
        else={<Text class="text-xl font-semibold tracking-tight text-foreground" role="header">Vanish</Text>}
      >
        {(now) => <StandingLine now={now()} />}
      </If>
    </View>
  );
}
