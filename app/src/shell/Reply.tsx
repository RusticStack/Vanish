// Below a chat: who works for it right now, and the composer, or the bar of a subagent that takes
// no messages.
import { Composer } from "../features/composer";
import { aloneChat, SubagentBar } from "../features/chat/alone";
import { AgentsAtWork } from "../features/subagents/running";
import type { ChatProps } from "./api";

export function Reply(props: ChatProps) {
  const alone = aloneChat(() => props.chat);
  return (
    <>
      <AgentsAtWork chat={props.chat} embedded={props.embedded} />
      <If when={alone()} else={<Composer {...props} />}>
        {(member) => <SubagentBar chat={props.chat!} member={member()} />}
      </If>
    </>
  );
}
