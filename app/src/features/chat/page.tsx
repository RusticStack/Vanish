// A web page the agent made, as the server took a picture of it.
import { Image, signal, View, type JSX } from "nsh";
import type { ChatPage } from "vanish-native";
import { attempt } from "../../shell/api";
import { openServerFile } from "../../shell/browser";
import { ContextMenu, type MenuEntry } from "../../ui";
import { addressOf, loading, openOutside, type Asset } from "./assets";
import { Leftover } from "./media";
import { once, type ChatView } from "./view";

/** The picture made for a column nearest to this one. */
const nearest = (page: ChatPage, column: number) => page.pictures.reduce((best, one) => (Math.abs(one.width - column) < Math.abs(best.width - column) ? one : best), page.pictures[0]!);

export function Page(props: { view: ChatView; page: ChatPage }) {
  const { view } = props;
  const page = (): Asset => ({ kind: "attachment", at: props.page.attachment, name: props.page.title });
  const outside = () => void attempt("Unable to open the page", openOutside(view, once(page)));
  const open = () => void attempt("Unable to open the page", addressOf(view, once(page)).then((address) => (openServerFile(address, view.chat?.server) ? undefined : openOutside(view, once(page)))));
  const items: MenuEntry[] = [
    { label: "Open in Vanish", icon: "globe", onSelect: open },
    { label: "Open in your browser", icon: "external-link", onSelect: outside },
  ];
  const line = () => <Leftover icon="globe" label={props.page.title} action="Open" onPress={open} />;
  return (
    <If when={props.page.pictures.length > 0} else={line()}>
      <Shown view={view} page={props.page} items={items} else={line()} onPress={open} />
    </If>
  );
}

function Shown(props: { view: ChatView; page: ChatPage; items: readonly MenuEntry[]; else: JSX.Element; onPress: () => void }) {
  const room = signal(props.view.column());
  const at = () => nearest(props.page, room());
  const picture = loading(props.view, () => ({ kind: "attachment", at: at().attachment, name: props.page.title }));
  return (
    <If when={!picture.failed()} else={props.else}>
      <View class="w-full" onLayout={(event) => room.set(event.bounds.size.width)}>
        <ContextMenu
          class="w-full"
          items={props.items}
          trigger={
            <View
              role="button"
              accessibilityLabel={`Open ${props.page.title}`}
              class="rounded-lg focus-visible:ring-2 focus-visible:ring-ring"
              // With `maxWidth` the row would be as high as for the whole column.
              style={{ width: Math.min(room(), at().width), aspectRatio: at().width / at().height }}
              onPress={props.onPress}
            >
              <If when={picture.src()}>{(src) => <Image src={src()} class="h-full w-full object-contain" onError={picture.onError} />}</If>
            </View>
          }
        />
      </View>
    </If>
  );
}
