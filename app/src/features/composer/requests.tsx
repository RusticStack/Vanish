// What the agent asks, above the text field: one request in front, the others a step away.
import { cleanup, computed, createMotion, Text, untracked, View, type JSX, type ViewRef } from "nsh";
import { Button as Press } from "nsh/base";
import { Button, cx, focusRing, Icon, phone } from "../../ui";
import { navigate, type ChatRef } from "../../shell/api";
import { ApprovalCard } from "./approval";
import type { AgentRequest, Composing } from "./data";
import { HandoffCard } from "./handoff";
import { PlanCard } from "./plan";
import { QuestionCard } from "./question";
import type { RequestCardProps } from "./request-frame";
import { SecretCard } from "./secret";
import { frontRequest, hasKeys, type ComposerState } from "./state";

function RequestBody(props: RequestCardProps): JSX.Element {
  if (props.request.approval) return <ApprovalCard {...props} />;
  if (props.request.question) return <QuestionCard {...props} />;
  if (props.request.plan) return <PlanCard {...props} />;
  if (props.request.secret) return <SecretCard {...props} />;
  return <HandoffCard {...props} />;
}

const kindName = (request: AgentRequest) =>
  request.approval?.title ?? (request.question ? "Question" : request.plan ? "Plan" : request.secret ? "Secret request" : "Move request");

/** Every request that waits, one at a time. */
export function Requests(props: {
  data: Composing;
  state: ComposerState;
  /** What waits and may be shown, oldest first. */
  requests: readonly AgentRequest[];
  fieldFocused: boolean;
  /** Takes the card, to give it the focus. */
  onCard: (card: ViewRef | null) => void;
  openChat?: (chat: ChatRef) => void;
}) {
  const front = computed(() => frontRequest(props.state, props.requests));
  const at = computed(() => props.requests.findIndex((request) => request === front()));
  const step = (by: number) => {
    const count = props.requests.length;
    props.state.front.set(props.requests[(untracked(at) + by + count) % count]!.id);
  };
  const several = computed(() => props.requests.length > 1);
  const folded = () => props.state.folded() !== null && props.state.folded() === front()?.id;
  const mine = hasKeys(props.data);
  const keyFor = (index: number) => (!mine() ? undefined : props.fieldFocused ? `alt+${index + 1}` : String(index + 1));
  return (
    <Each of={front() ? [front()!] : []} key={(request) => request.id}>
      {(request) => (
        <View
          ref={(card: ViewRef) => {
            props.onCard(card);
            cleanup(() => props.onCard(null));
          }}
          style={createMotion({ enter: "fadeIn", duration: 150 }).style}
          class="mx-5.5 overflow-hidden rounded-t-2xl border border-b-0 border-border bg-card focus-visible:ring-2 focus-visible:ring-ring"
          focusable
          accessible={false}
          role="group"
          accessibilityLabel={`${kindName(request())}${props.requests.length > 1 ? `, ${at() + 1} of ${props.requests.length}` : ""}`}
          accessibilityLiveRegion="polite"
          testID="request"
        >
          <If when={!!request().from || several()}>
            <View class="min-h-7 flex-row items-center gap-1 border-b border-border px-3">
              <If when={request().from}>
                <Button
                  variant="ghost-muted"
                  size="xs"
                  icon="bot"
                  label={`Asked by ${request().from}`}
                  hint="Open that chat"
                  onPress={() => (props.openChat ?? ((chat) => navigate({ name: "chat", chat })))(request().chat)}
                />
              </If>
              <View class="flex-1" />
              <If when={several()}>
                  <Button variant="ghost-muted" size="icon-xs" icon="chevron-left" accessibilityLabel="Previous request" hint="Previous request" onPress={() => step(-1)} />
                  <Text class="text-xs text-muted-foreground">{`${at() + 1} of ${props.requests.length} waiting`}</Text>
                  <Button variant="ghost-muted" size="icon-xs" icon="chevron-right" accessibilityLabel="Next request" hint="Next request" onPress={() => step(1)} />
              </If>
            </View>
          </If>
          <If when={folded()}>
            <Press
              class={cx("min-h-9 flex-row items-center gap-2 px-3 hover:bg-accent", phone("min-h-12"), focusRing)}
              expanded={false}
              accessibilityLabel={`${kindName(request())}, show`}
              onPress={() => props.state.folded.set(null)}
            >
              <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{kindName(request())}</Text>
              <Text class="text-xs text-muted-foreground">Waiting for you</Text>
              <Icon name="chevron-up" size="sm" />
            </Press>
          </If>
          {/* Kept while folded: a secret half typed is nowhere else. */}
          <View class={folded() ? "hidden" : ""}>
            <RequestBody
              data={props.data}
              state={props.state}
              request={request()}
              disabled={folded() || request().problem !== null || !props.data.connected() || props.state.answered().has(request().id)}
              keyFor={keyFor}
              onFold={() => props.state.folded.set(request().id)}
            />
          </View>
        </View>
      )}
    </Each>
  );
}
