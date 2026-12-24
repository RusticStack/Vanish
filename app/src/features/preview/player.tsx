// The floating player: one page over the chat while the panel is closed or shows something else.
import { untracked, View } from "nsh";
import type { BrowserTab } from "vanish-native";
import { FloatingFrame } from "../../shell/api";
import { Spinner } from "../../ui";
import { ControlBar, Stage, usePage } from "./stage";
import { NotShown, Unreachable } from "./start";
import { float, floating, KIND, showInPanel, titleOf, type Session } from "./state";

const FIRST_RATIO = 1.6;

function Player(props: { session: Session; tab: BrowserTab }) {
  // A player belongs to one tab: it is made anew for another.
  const { session, home, tab } = untracked(() => ({ session: props.session, home: props.session.home, tab: props.tab.id }));
  const page = usePage();
  const ratio = () => {
    const { size } = props.tab;
    return page.state().ratio ?? (size ? size.width / size.height : FIRST_RATIO);
  };
  return (
    <FloatingFrame
      home={home}
      kind={KIND}
      label="Floating browser preview"
      title={titleOf(props.tab)}
      icon="globe"
      ratio={ratio()}
      onPanel={() => showInPanel(home, tab, untracked(() => titleOf(props.tab)))}
      bar={<ControlBar page={page} />}
    >
      <>
        <Stage home={home} tab={tab} page={page} followSize={false} onPopup={(popup) => float(home, popup)} onLeave={() => {}} />
        <If when={props.tab.phase === "failed"}>
          <Unreachable tab={props.tab} disabled={!page.ours()} onReload={() => page.view()?.reload()} />
        </If>
        <If when={props.tab.phase === "file"}>
          <NotShown session={session} tab={props.tab} />
        </If>
        <If when={page.state().link === "live" && !page.state().drawn && !page.state().stalled && props.tab.phase === "loading"}>
          <View class="pointer-events-none absolute inset-0 items-center justify-center">
            <Spinner label="Loading the page" tone="muted" />
          </View>
        </If>
      </>
    </FloatingFrame>
  );
}

export function Players(props: { session: Session }) {
  const shown = () => {
    const tab = props.session.find(floating(props.session.home) ?? "");
    return tab ? [tab] : [];
  };
  return (
    <Each of={shown()} key={(tab) => tab.id}>
      {(tab) => <Player session={props.session} tab={tab()} />}
    </Each>
  );
}
