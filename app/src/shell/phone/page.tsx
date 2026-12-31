// One page of the phone: its header, and its content as a card under it.
import { keyboardFrame, safeArea, Text, View, type JSX } from "nsh";
import { NavPage } from "nsh/base";
import { SampleBar } from "../../features/phone/sample";
import { Button, cx } from "../../ui";
import { goBack } from "../navigation";

interface PageProps {
  title: string;
  /** Muted, under the title. */
  subtitle?: string;
  /** In place of the title: a field, a mark. */
  heading?: JSX.Element;
  /** Around the title, which it is given: a menu. */
  wrap?: (title: JSX.Element) => JSX.Element;
  /** At the end of the header, at most four buttons. */
  actions?: JSX.Element;
  /** Null on the first page. */
  onBack?: (() => void) | null;
  children?: JSX.Element;
}

export function Page(props: PageProps) {
  return (
    <NavPage title={props.title} headerVisible={false}>
      <Frame {...props} />
    </NavPage>
  );
}

/** Ends above the keyboard, or above the system's bar while there is none. */
export function AboveKeyboard(props: { children: JSX.Element }) {
  return (
    <View class="min-h-0 flex-1 pb-[env(keyboard-inset-height)]">
      {props.children}
      <View style={{ height: keyboardFrame().height > 0 ? 0 : safeArea().bottom }} />
    </View>
  );
}

/** A `Page` without a stack around it. */
export function Frame(props: PageProps) {
  const back = () => (props.onBack === undefined ? goBack : props.onBack);
  const title = () => (
    <View class="min-h-12 min-w-0 flex-1 justify-center">
      <Text class="truncate text-lg font-medium leading-6 text-foreground" role="header">{props.title}</Text>
      <If when={props.subtitle}>{(subtitle) => <Text class="truncate text-xs text-muted-foreground">{subtitle()}</Text>}</If>
    </View>
  );
  return (
    <View class="flex-1 bg-card pt-[env(safe-area-inset-top)]">
      <SampleBar />
      <View class={cx("min-h-14 flex-row items-center gap-1 pb-1 pr-2", back() ? "pl-1" : "pl-5")}>
        <If when={back()}>{(leave) => <Button variant="ghost" size="icon" icon="arrow-left" accessibilityLabel="Go back" onPress={() => leave()()} />}</If>
        {props.heading ?? (props.wrap ? props.wrap(title()) : title())}
        {props.actions}
      </View>
      <View class="min-h-0 flex-1 overflow-hidden rounded-t-3xl bg-background">{props.children}</View>
    </View>
  );
}
