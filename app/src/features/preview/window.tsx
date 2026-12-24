// A page in a small window that stays above the others, to watch while the app shows something else.
import { effect, signal, Text, untracked, View } from "nsh";
import { currentWindow, Window } from "nsh/desktop";
import type { BrowserTab } from "vanish-native";
import type { ChatHome } from "../../shell/api";
import { Button, Spinner } from "../../ui";
import { LoosePage } from "./player";
import { ControlBar, usePage } from "./stage";
import { endFloat, float, startSession, titleOf } from "./state";

function PageWindow(props: { home: ChatHome; tab: string }) {
  const window = currentWindow();
  const { home } = props;
  const shown = signal(props.tab);
  const session = startSession(home, "window", (news) => {
    const gone = news.closed.find((closed) => closed.tab === untracked(shown));
    if (gone?.opener) shown.set(gone.opener);
    else if (gone) window.close();
  });
  const page = usePage();
  const tab = () => session.find(shown());
  effect(() => {
    const now = tab();
    if (now) window.set({ title: titleOf(now) });
  });
  const back = () => {
    float(home, untracked(shown));
    window.close();
  };
  return (
    <View class="flex-1 bg-background">
      <View class="h-10 flex-row items-center gap-1 pl-3" desktop={{ windowDrag: true }} style={{ paddingRight: window.titleBar().right + 4 }}>
        <Text class="min-w-0 flex-1 truncate text-xs font-medium text-foreground" role="header">
          {tab() ? titleOf(tab()!) : "Browser"}
        </Text>
        <Button variant="ghost" size="icon-xs" icon="picture-in-picture-2" accessibilityLabel="Float over the chat again" hint="Float over the chat again" onPress={back} />
      </View>
      <View class="min-h-0 flex-1">
        <Each of={tab() ? [tab()!] : []} key={(tab) => tab.id}>
          {(tab) => <LoosePage session={session} tab={tab()} page={page} onTab={shown.set} />}
        </Each>
        <If when={!tab()}>
          <View class="flex-1 items-center justify-center">
            <Spinner label="Opening the page" tone="muted" />
          </View>
        </If>
      </View>
      <ControlBar page={page} />
    </View>
  );
}

/** Takes a page out of the app. Its window closes with the page. */
export function openPageWindow(home: ChatHome, tab: BrowserTab) {
  // The chat of the window stays the one it is now.
  const fixed: ChatHome = { ...home, chat: home.chat };
  Window.open(() => <PageWindow home={fixed} tab={tab.id} />, {
    id: `page-${home.server}/${tab.id}`,
    title: titleOf(tab),
    titleBar: { style: "hidden", height: 40 },
    level: "floating",
    defaultSize: { width: 560, height: 420 },
    minSize: { width: 280, height: 220 },
  }).focus();
  endFloat(home);
}
