// Below a chat: the composer, or the bar of a subagent that takes no messages.
import { Composer } from "../features/composer";
import { aloneChat, SubagentBar } from "../features/subagents/bar";
import type { ChatProps } from "./api";

export function Reply(props: ChatProps) {
  const alone = aloneChat(() => props.chat);
  return (
    <If when={alone()} else={<Composer {...props} />}>
      {(member) => <SubagentBar server={props.chat?.server ?? props.server} member={member()} />}
    </If>
  );
}
