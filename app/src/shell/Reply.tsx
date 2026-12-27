// Below a chat: who works for it right now, and the composer, or the bar of a subagent that takes
// no messages.
import { Composer } from "../features/composer";
import { aloneChat, SubagentBar } from "../features/chat/alone";
import { AgentsAtWork } from "../features/subagents/running";
import type { ChatProps } from "./api";

export function Reply(props: ChatProps & { /** The right panel has room beside this chat. Left out where nothing opens by itself. */ panelFits?: () => boolean }) {
  const alone = aloneChat(() => props.chat);
  return (
    <>
      <AgentsAtWork chat={props.chat} embedded={props.embedded} panelFits={props.panelFits} />
      <If when={alone()} else={<Composer chat={props.chat} server={props.server} projectId={props.projectId} embedded={props.embedded} focused={props.focused} />}>
        {(member) => <SubagentBar chat={props.chat!} member={member()} />}
      </If>
    </>
  );
}
