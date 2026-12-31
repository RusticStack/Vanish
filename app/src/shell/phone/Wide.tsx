// A tablet and an unfolded phone: the desktop's panes, between the system's bars and above the keyboard.
import { cleanup, effect, keyboardFrame, safeArea, View } from "nsh";
import { BackHandler } from "nsh/mobile";
import { SampleBar } from "../../features/phone/sample";
import { SharedBar } from "../../features/phone/shared";
import { canGoBack, goBack } from "../navigation";
import { Panes } from "../Shell";
import { StandingLine, useStanding } from "./connection";

export function Wide() {
  const standing = useStanding();
  effect(() => {
    if (canGoBack()) cleanup(BackHandler.on("press", () => (goBack(), true)));
  });
  return (
    <View class="flex-1 bg-sidebar pb-[env(keyboard-inset-height)] pt-[env(safe-area-inset-top)]">
      <SampleBar />
      <SharedBar />
      <If when={standing()}>{(now) => <View class="px-3"><StandingLine now={now()} /></View>}</If>
      <View class="min-h-0 flex-1"><Panes /></View>
      <View style={{ height: keyboardFrame().height > 0 ? 0 : safeArea().bottom }} />
    </View>
  );
}
