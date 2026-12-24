// The floating player: one page over the chat while the panel is closed or shows something else.
import { untracked, View } from "nsh";
import type { BrowserTab } from "vanish-native";
import { FloatingFrame } from "../../shell/api";
import { Button, onPhone, Spinner } from "../../ui";
import { ControlBar, Stage, usePage, type Page } from "./stage";
import { NotShown, Unreachable } from "./start";
import { openPageWindow } from "./window";
import { float, floating, KIND, showInPanel, titleOf, type Session } from "./state";

const FIRST_RATIO = 1.6;

/** A page without a panel, and what stands in for it. */
export function LoosePage(props: { session: Session; tab: BrowserTab; page: Page; onTab: (tab: string) => void }) {
  const { page } = props;
  return (
    <>
      <Stage
        home={props.session.home}
        tab={props.tab}
        page={page}
        followSize={false}
        onPopup={props.onTab}
        onOpen={(url) => void props.session.open({ url, profile: props.tab.profile }).then((opened) => opened && props.onTab(opened))}
        onLeave={() => {}}
      />
      <If when={props.tab.phase === "failed"}>
        <Unreachable tab={props.tab} disabled={!page.ours()} onReload={() => page.view()?.reload()} />
      </If>
      <If when={props.tab.phase === "file"}>
        <NotShown session={props.session} tab={props.tab} />
      </If>
      <If when={page.state().link === "live" && !page.state().drawn && !page.state().stalled && props.tab.phase === "loading"}>
        <View class="pointer-events-none absolute inset-0 items-center justify-center">
          <Spinner label="Loading the page" tone="muted" />
        </View>
      </If>
    </>
  );
}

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
      onPanel={session.role === "chat" ? () => showInPanel(home, tab, untracked(() => titleOf(props.tab))) : undefined}
      actions={
        <If when={!onPhone()}>
          <Button variant="ghost" size="icon-xs" icon="app-window" accessibilityLabel="Open in its own window" hint="Open in its own window" onPress={() => openPageWindow(home, untracked(() => props.tab))} />
        </If>
      }
      bar={<ControlBar page={page} />}
    >
      <LoosePage session={session} tab={props.tab} page={page} onTab={(tab) => float(home, tab)} />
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
