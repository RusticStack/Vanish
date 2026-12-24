// What a page logged, as plain lines: the level, the text and where it comes from.
import { List, signal, Text, View } from "nsh";
import type { BrowserConsoleLevel, BrowserConsoleLine } from "vanish-native";
import { Button, cx, Icon, onPhone, tooltip, type IconName, type IconTone } from "../../ui";

const levels: Record<BrowserConsoleLevel, { name: string; icon: IconName; tone: IconTone; text: string }> = {
  error: { name: "Error", icon: "circle-alert", tone: "destructive", text: "text-destructive-foreground" },
  warning: { name: "Warning", icon: "triangle-alert", tone: "warning", text: "text-warning-foreground" },
  info: { name: "Info", icon: "info", tone: "muted", text: "text-foreground" },
  debug: { name: "Debug", icon: "bug", tone: "muted", text: "text-muted-foreground" },
};

/** Lines kept while the panel shows their tab. */
const LINES = 500;
const LINE = 24;
const HEIGHT = 200;

// The last line that was cleared, by tab: the server still has it for the agents.
const cleared = new Map<string, number>();

/** The lines of a tab since it was cleared. */
export function consoleLines(tab: string) {
  const lines = signal<readonly BrowserConsoleLine[]>([]);
  return {
    lines,
    add: (more: readonly BrowserConsoleLine[]) => lines.update((now) => [...now, ...more.filter((line) => line.number > (cleared.get(tab) ?? 0))].slice(-LINES)),
    clear: () =>
      lines.update((now) => {
        const last = now.at(-1);
        if (last) cleared.set(tab, last.number);
        return [];
      }),
  };
}

/** The end of a place: `orders.js:18:11`. */
export function shortPlace(place: string) {
  const [, address, at] = /^(.*?)((?::\d+){0,2})$/.exec(place)!;
  const file = address!.replace(/[?#].*$/, "").split("/").filter(Boolean).at(-1) ?? address!;
  return file + at!;
}

function Line(props: { line: BrowserConsoleLine }) {
  const level = () => levels[props.line.level];
  return (
    <View class="flex-row items-start gap-2 px-3 py-1" style={{ minHeight: LINE }}>
      <View class="h-4 justify-center" accessible accessibilityLabel={level().name}>
        <Icon name={level().icon} size="xs" tone={level().tone} />
      </View>
      <View class={cx("min-w-0 flex-1 gap-x-3", onPhone() ? "flex-col" : "flex-row")}>
        <Text class={cx("min-w-0 font-mono text-xs", !onPhone() && "flex-1", level().text)}>{props.line.text}</Text>
        <If when={props.line.place}>
          {(place) => (
            <Text class={cx("truncate text-xs text-muted-foreground", !onPhone() && "max-w-40")} tooltip={tooltip(place(), undefined, "top")}>
              {shortPlace(place())}
            </Text>
          )}
        </If>
      </View>
    </View>
  );
}

export function Console(props: { lines: readonly BrowserConsoleLine[]; onClear: () => void; onClose: () => void }) {
  return (
    <View class="border-t border-border" style={{ height: HEIGHT }} role="group" accessibilityLabel="Console">
      <View class={cx("flex-row items-center gap-1 border-b border-border pl-3 pr-2", onPhone() ? "h-12" : "h-8")}>
        <Text class="min-w-0 flex-1 text-xs font-medium text-foreground">Console</Text>
        <Button variant="ghost-muted" size="xs" label="Clear" disabled={props.lines.length === 0} onPress={props.onClear} />
        <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close the console" hint="Close the console" onPress={props.onClose} />
      </View>
      <View class="min-h-0 flex-1" selectable>
        <List
          class="min-h-0 flex-1"
          each={props.lines}
          keyExtractor={(line) => String(line.number)}
          estimatedItemSize={LINE}
          initialScrollAtEnd
          maintainVisibleContentPosition={{ autoscrollToBottomThreshold: LINE }}
          accessibilityLabel="Lines of the console"
          empty={<Text class="px-3 py-2 text-xs text-muted-foreground">The page has logged nothing.</Text>}
        >
          {(line) => <Line line={line()} />}
        </List>
      </View>
    </View>
  );
}
