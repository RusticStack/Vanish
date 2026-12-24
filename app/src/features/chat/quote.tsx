// A text of an answer that a message of the user quotes, with what the user says to it.
import { Text, View } from "nsh";
import type { ChatQuote } from "vanish-native";
import { findThread } from "../../shell/api";
import { askedToShow } from "../../shell/find";
import { openChat } from "./links";
import type { ChatView } from "./view";

const LABEL = 64;
const short = (text: string) => (text.length > LABEL ? `${text.slice(0, LABEL)}…` : text);
const oneLine = (text: string) => text.replace(/\s+/g, " ");

export function Quote(props: { view: ChatView; quote: ChatQuote; reply?: boolean; title?: string }) {
  const { quote, view } = props;
  const chat = { server: quote.server ?? view.chat?.server ?? "local", thread: quote.thread };
  const go = () => {
    if (chat.thread === view.chat?.thread && !quote.server) return view.wanted.set({ item: quote.message, quote: quote.text });
    askedToShow.set({ chat, message: quote.message, quote: quote.text });
    const other = findThread(chat);
    // The list has no side chats and subagents.
    openChat(view, { ...chat, title: other?.title }, !other);
  };
  return (
    <View class="w-full gap-1.5">
      <View
        role="link"
        class="w-full gap-0.5 rounded-lg bg-background/60 px-2.5 py-1.5 hover:bg-background focus-visible:ring-2 focus-visible:ring-ring"
        accessibilityLabel={`${props.reply ? "Go to the response this replies to" : "Go to quoted response"}: ${short(oneLine(quote.comment ?? quote.text))}`}
        onPress={go}
      >
        <If when={props.title}>{(title) => <Text class="truncate text-xs font-medium text-foreground">{title()}</Text>}</If>
        <Text class="line-clamp-2 text-sm text-muted-foreground">
          {quote.before ? `…${oneLine(quote.before)}` : ""}
          <Text class="bg-foreground/12 text-foreground">{oneLine(quote.text)}</Text>
          {quote.after ? `${oneLine(quote.after)}…` : ""}
        </Text>
      </View>
      <If when={quote.comment}>{(comment) => <Text class="text-sm text-foreground">{comment()}</Text>}</If>
    </View>
  );
}
