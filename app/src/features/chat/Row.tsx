// One row of a chat, by its kind.
import { computed, View, type JSX } from "nsh";
import type { ChatRow, ChatRowBody } from "vanish-native";
import { attempt } from "../../shell/api";
import { Answer, Meta, Sent } from "./answer";
import { openOutside } from "./assets";
import { Images, Leftover } from "./media";
import { Opening } from "./opening";
import { Plan } from "./plan";
import { Prompt } from "./prompt";
import { Setup } from "./setup";
import { dataOf, type ChatView } from "./view";
import { Agents, Failure, Group, Live, Marker, Thinking, TurnFold, Work, Working } from "./work";

export function Row(props: { view: ChatView; row: ChatRow }) {
  const kind = computed(() => props.row.body.kind);
  const data = <K extends ChatRowBody["kind"]>(name: K) => dataOf(() => props.row.body, name);
  // Made again only when the cell gets a row of another kind.
  const body = (): JSX.Element => {
    const now = kind();
    switch (now) {
      case "user": {
        const prompt = data(now);
        return <Prompt view={props.view} prompt={prompt()} />;
      }
      case "answer": {
        const answer = data(now);
        return <Answer view={props.view} answer={answer()} />;
      }
      case "answerMeta": {
        const meta = data(now);
        return (
          <View class="group w-full px-1">
            <Meta view={props.view} meta={meta()} always />
          </View>
        );
      }
      case "sent": {
        const sent = data(now);
        return <Sent view={props.view} sent={sent()} />;
      }
      case "script": {
        const script = data(now);
        return <Opening view={props.view} script={script()} />;
      }
      case "work": {
        const work = data(now);
        return <Work view={props.view} work={work()} />;
      }
      case "live": {
        const live = data(now);
        return <Live view={props.view} live={live()} />;
      }
      case "group": {
        const group = data(now);
        return <Group view={props.view} group={group()} />;
      }
      case "failure": {
        const failure = data(now);
        return <Failure view={props.view} failure={failure()} />;
      }
      case "thinking": {
        const thinking = data(now);
        return <Thinking view={props.view} thinking={thinking()} />;
      }
      case "working": {
        const working = data(now);
        return <Working view={props.view} working={working()} />;
      }
      case "images": {
        const images = data(now);
        return <Images view={props.view} images={images()} />;
      }
      case "turnFold": {
        const fold = data(now);
        return <TurnFold view={props.view} fold={fold()} />;
      }
      case "attemptFold": {
        const fold = data(now);
        return <TurnFold view={props.view} fold={fold()} attempt />;
      }
      case "marker": {
        const marker = data(now);
        return <Marker view={props.view} marker={marker()} />;
      }
      case "agents": {
        const agents = data(now);
        return <Agents view={props.view} agents={agents()} />;
      }
      case "plan": {
        const plan = data(now);
        return <Plan view={props.view} plan={plan()} />;
      }
      case "page": {
        const page = data(now);
        return (
          <Leftover
            icon="globe"
            label={page().title}
            action="Open in browser"
            onPress={() => void attempt("Unable to open the page", openOutside(props.view, { kind: "attachment", at: page().attachment, name: page().title }))}
          />
        );
      }
      case "app": {
        const app = data(now);
        return <Leftover icon="app-window" label={`${app().tool} · ${app().server}`} />;
      }
      case "setup": {
        const setup = data(now);
        return <Setup view={props.view} setup={setup()} />;
      }
    }
  };
  return <View style={{ paddingBottom: props.row.gap }}>{body()}</View>;
}
