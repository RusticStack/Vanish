// Hold the first real answer between Rust and Find until the other chat has its own match.
import "../../src/shell/start";
import "../../src/ui/fonts";
import "../../src/shell/provide";
import { cleanup, mount, signal, Text, View } from "nsh";
import { ChatFeed } from "vanish-native";
import { Find } from "../../src/features/chat/find";
import { sampleOf } from "../../src/features/chat/samples";
import { openView, type ChatView } from "../../src/features/chat/view";
import { Button } from "../../src/ui";

const thread = signal("queue");
const status = signal("");
let deliver: () => void;
// Keep the last match observable even after the Find that published it went away.
const found = signal<ReturnType<ChatView["found"]>>(null);

function Search(props: { thread: string }) {
  const chat = { thread: props.thread, server: "local" };
  const feed = ChatFeed.sample(sampleOf(chat));
  const view = openView(chat, feed, true);
  cleanup(view.end);
  const find: ChatFeed["find"] = async (...args) => {
    const result = await feed.find(...args);
    if (chat.thread === "queue") {
      await new Promise<void>((ready) => {
        deliver = ready;
        status.set(`${result.total} matches held`);
      });
      status.set("Reply delivered");
    }
    return result;
  };
  const delayed = new Proxy(feed, { get: (target, key) => key === "find" ? find : Reflect.get(target, key) });
  return <Find view={{ ...view, feed: delayed, found }} first={() => null} onClose={() => {}} />;
}

mount(() => (
  <View class="flex-1 justify-center gap-2 bg-background p-4">
    <Text class="text-foreground">{thread() === "queue" ? "Refactor the event queue" : "Write the setup guide"}</Text>
    <Text class="text-foreground">{status()}</Text>
    <Text class="text-foreground">{`Match for ${found()?.query ?? "nothing"}`}</Text>
    <Button label="Switch chat" onPress={() => thread.set("docs")} />
    <Button label="Deliver reply" onPress={() => deliver()} />
    <Each of={[thread()]} key={(id) => id}>{(id) => <Search thread={id()} />}</Each>
  </View>
));
