// SnapShots: whether a shortcut captures windows for the message, and which.
import { cleanup, signal, Text, untracked } from "nsh";
import { commandOn, setSetting, setting } from "../../shell/api";
import { askSnapShotWay, recordingShortcut, snapShotShortcut, snapShotWay } from "../../shell/snapshots";
import { cx, EmptyState, ShortcutInput } from "../../ui";
import { refusal, TAKEN } from "./capture-keys";
import type { Entry } from "./catalogue/types";
import { commandLabel } from "./keybindings/rows";
import { CataloguePage } from "./page";
import { SettingRow } from "./row";

const states = {
  checking: "Checking shortcut…",
  ready: "Ready to capture",
  taken: TAKEN,
};

function ShortcutRow(props: { entry: Entry }) {
  const keys = () => setting("snapShotShortcut");
  /** Of the last keys pressed, as long as nothing else was chosen since. */
  const refused = signal<{ kept: string; why: string } | null>(null);
  const why = () => {
    const last = refused();
    return last?.kept === keys() ? last.why : null;
  };
  const choose = (pressed: string) => {
    const command = untracked(() => commandOn(pressed));
    const problem = pressed === "" ? null : refusal(pressed, command ? commandLabel(command) : null);
    // The field keeps the keyboard, but the shortcut is heard again.
    recordingShortcut.set(false);
    refused.set(problem === null ? null : { kept: untracked(keys), why: problem });
    if (problem === null) setSetting("snapShotShortcut", pressed);
  };
  const note = () => {
    if (!setting("snapShotEnabled")) return null;
    if (recordingShortcut()) return "Press your shortcut. Esc cancels.";
    return why() ?? (keys() === "" ? "No shortcut. The command palette can still take a SnapShot." : states[snapShotShortcut()]);
  };
  const bad = () => !recordingShortcut() && (why() !== null || (keys() !== "" && snapShotShortcut() === "taken"));
  cleanup(() => recordingShortcut.set(false));
  return (
    <SettingRow
      entry={props.entry}
      description={snapShotWay() === "desktop" ? "Works in any app. Your desktop then asks what to capture." : undefined}
      note={
        <If when={note()}>
          {(text) => (
            <Text class={cx("pt-0.5 text-xs", bad() ? "text-destructive-foreground" : "text-muted-foreground")} accessibilityLiveRegion="polite">
              {text()}
            </Text>
          )}
        </If>
      }
    >
      <ShortcutInput
        class="w-36"
        value={keys()}
        disabled={!setting("snapShotEnabled")}
        accessibilityLabel="Capture shortcut"
        onChange={choose}
        onFocus={() => recordingShortcut.set(true)}
        onBlur={() => recordingShortcut.set(false)}
      />
    </SettingRow>
  );
}

export function SnapshotsPage() {
  void askSnapShotWay();
  return (
    <If
      when={snapShotWay() === "none"}
      else={<CataloguePage page="snapshots" custom={{ "snap-shot-shortcut": (entry) => <ShortcutRow entry={entry} /> }} />}
    >
      <EmptyState title="SnapShots need a desktop that lets apps take pictures" description="Vanish asks through the desktop's screenshot portal, and this desktop has none." />
    </If>
  );
}
