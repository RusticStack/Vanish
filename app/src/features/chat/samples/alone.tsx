// The bar in place of the message field by itself, for its test: one agent that is done, one that works.
import "../../../shell/start";
import "../../../ui/fonts";
import "../../../shell/provide";
import { mount, Text, View } from "nsh";
import type { ChatLone } from "vanish-native";
import { currentChat } from "../../../shell/api";
import { SubagentBar } from "../alone";

const done: ChatLone = {
  parent: "queue",
  provider: "claude",
  model: "Opus 5.6",
  effort: "High",
  hasWork: false,
  state: "completed",
  startedAt: 1000,
  endedAt: 181_000,
};
const works: ChatLone = { model: "Haiku 5.5", hasWork: true, state: "running", startedAt: Date.now() - 65_000 };

mount(() => (
  <View class="flex-1 justify-end bg-background">
    <Text>{`Shown: ${currentChat()?.thread ?? "nothing"}`}</Text>
    <SubagentBar chat={{ server: "local", thread: "review" }} member={done} />
    <SubagentBar chat={{ server: "local", thread: "reader" }} member={works} />
  </View>
));
