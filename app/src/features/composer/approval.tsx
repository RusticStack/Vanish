import { computed, Text } from "nsh";
import { Button, Menu, Popover, type ButtonVariant } from "../../ui";
import type { ApprovalDecision } from "./data";
import { KeyButton, RequestFrame, useNumberKeys, type RequestCardProps } from "./request-frame";
import { answerOnce } from "./state";
import { isLong, RequestPatch, RequestText } from "./viewer";

const TEXT_ROWS = 6;

const variants: Partial<Record<ApprovalDecision, ButtonVariant>> = { accept: "default" };

/** A command, a change or an access to allow or decline. */
export function ApprovalCard(props: RequestCardProps) {
  const approval = () => props.request.approval!;
  const decide = (decision: ApprovalDecision) =>
    void answerOnce(props.state, props.request, () => props.data.decide(props.request, decision, null));
  // "Decline and stop" ends the turn, so it takes a second step.
  const visible = computed(() => approval().options.filter((option) => option.decision !== "cancel"));
  const rest = () => approval().options.filter((option) => option.decision === "cancel");
  const long = computed(() => isLong(approval().text, approval().patch, TEXT_ROWS));
  useNumberKeys(
    props.data,
    () => (props.disabled ? 0 : visible().length),
    (index) => decide(visible()[index]!.decision),
  );
  return (
    <RequestFrame
      icon="shield"
      title={approval().title}
      onFold={props.onFold}
      note={approval().appName}
      problem={props.request.problem ?? props.state.failures().get(props.request.id)}
      actions={(tight) => (
        <>
          <If when={approval().whyAsked}>
            <Popover
              placement="top"
              align="end"
              width="md"
              padding="compact"
              trigger={
                <Button
                  variant="ghost-muted"
                  size={tight() ? "icon-xs" : "xs"}
                  icon={tight() ? "circle-question-mark" : undefined}
                  label={tight() ? undefined : "Why am I being asked this?"}
                  accessibilityLabel="Why am I being asked this?"
                  hint={tight() ? "Why am I being asked this?" : undefined}
                />
              }
            >
              <Text class="text-xs text-popover-foreground">{approval().whyAsked}</Text>
            </Popover>
          </If>
          <If when={long()}>
            <Button
              variant="ghost-muted"
              size="icon-xs"
              icon={props.state.expanded() ? "minimize-2" : "maximize-2"}
              accessibilityLabel={props.state.expanded() ? "Show less" : "Show all of it"}
              hint={props.state.expanded() ? "Show less" : "Show all of it"}
              onPress={() => props.state.expanded.update((on) => !on)}
            />
          </If>
        </>
      )}
      footer={
        <If when={!props.request.problem}>
            <Each of={visible()} key={(option) => option.decision}>
              {(option, index) => (
                <KeyButton
                  label={option().label}
                  keys={props.keyFor(index())}
                  icon={option().warning ? "triangle-alert" : undefined}
                  hint={option().warning ?? undefined}
                  variant={variants[option().decision]}
                  disabled={props.disabled}
                  onPress={() => decide(option().decision)}
                />
              )}
            </Each>
            <If when={rest().length > 0}>
              <Menu
                placement="top"
                trigger={<Button variant="ghost-muted" size="icon-sm" icon="ellipsis" accessibilityLabel="More ways to answer" hint="More ways to answer" disabled={props.disabled} />}
                items={rest().map((option) => ({ label: option.label, icon: "circle-stop", onSelect: () => decide(option.decision) }))}
              />
            </If>
        </If>
      }
    >
      <If when={approval().text}>
        <RequestText
          text={approval().text}
          language={approval().language}
          marks={approval().marks}
          accessibilityLabel={approval().title}
          rows={TEXT_ROWS}
          expanded={props.state.expanded() && !approval().patch}
        />
      </If>
      <If when={approval().patch}>{(patch) => <RequestPatch patch={patch()} expanded={props.state.expanded()} />}</If>
      <If when={long()}><Text class="text-xs text-muted-foreground">There is more than fits here. Scroll to read all of it.</Text></If>
      <If when={approval().reason}><Text class="text-xs text-muted-foreground">{approval().reason}</Text></If>
    </RequestFrame>
  );
}
