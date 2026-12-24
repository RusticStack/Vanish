import { Text, untracked, View, windowSize } from "nsh";
import { TextView, type TextViewClasses } from "nsh/base";
import { Button, ScrollArea } from "../../ui";
import { KeyButton, RequestFrame, useNumberKeys, type RequestCardProps } from "./request-frame";
import { currentChat, navigate } from "../../shell/api";
import { answerOnce } from "./state";

/** Markdown inside a request: the size of the app's text, code as elsewhere. */
export const prose: TextViewClasses = {
  root: "gap-2 text-foreground",
  heading1: "text-base font-semibold",
  heading2: "text-sm font-semibold",
  heading3: "text-sm font-semibold",
  heading4: "text-sm font-medium",
  code: "rounded-sm bg-foreground/7 px-1 font-mono text-xs",
  codeBlock: "rounded-lg border border-border bg-code p-2.5",
  codeBlockCode: "font-mono text-xs",
};

/** What Send does with a plan is up to the user: go on planning, or one of these. */
const CHOICES = [
  { label: "Implement", newChat: false },
  { label: "Implement in a new chat", newChat: true },
] as const;

export function PlanCard(props: RequestCardProps) {
  const plan = () => props.request.plan!;
  const implement = (index: number) => {
    const from = untracked(currentChat);
    void answerOnce(props.state, props.request, async () => {
      const chat = await props.data.implement(props.request, CHOICES[index]!.newChat);
      // Somebody who went on to another chat meanwhile stays there.
      if (chat && untracked(currentChat) === from) navigate({ name: "chat", chat });
    });
  };
  const dismiss = () => void answerOnce(props.state, props.request, () => props.data.dismissPlan(props.request));
  const expanded = () => props.state.expanded();
  useNumberKeys(props.data, () => (props.disabled ? 0 : CHOICES.length), implement);
  return (
    <RequestFrame
      icon="list-todo"
      title={plan().title}
      onFold={props.onFold}
      problem={props.request.problem ?? props.state.failures().get(props.request.id)}
      actions={() => (
        <>
          <Button
            variant="ghost-muted"
            size="icon-xs"
            icon={expanded() ? "minimize-2" : "maximize-2"}
            accessibilityLabel={expanded() ? "Show less" : "Show more of the plan"}
            hint={expanded() ? "Show less" : "Show more of the plan"}
            onPress={() => props.state.expanded.set(!untracked(props.state.expanded))}
          />
          <Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel="Close the plan" hint="Close the plan; it stays in the chat" disabled={props.disabled} onPress={dismiss} />
        </>
      )}
      footer={
        <>
          {CHOICES.map((choice, index) => (
            <KeyButton label={choice.label} keys={props.keyFor(index)} variant={index === 0 ? "default" : "outline"} disabled={props.disabled} onPress={() => implement(index)} />
          ))}
        </>
      }
    >
      <View style={{ maxHeight: windowSize().height * (expanded() ? 0.55 : 0.28) }}>
        <ScrollArea class="shrink" contentClass="pr-2">
          <TextView markdown={plan().markdown} classes={prose} selectable class="text-sm" />
        </ScrollArea>
      </View>
    </RequestFrame>
  );
}
