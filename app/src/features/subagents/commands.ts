// The commands about the agent of the open chat, for the palette.
import { untracked } from "nsh";
import { FamilyFeed, Live } from "vanish-native";
import { attempt, currentChat, findThread, openSurface, registerCommands } from "../../shell/api";
import { toast } from "../../ui";

async function restart() {
  const chat = untracked(currentChat)!;
  if (!Live.fixtures()) await FamilyFeed.restart(chat.server, chat.thread);
  toast({ type: "success", title: "Agent session will restart", description: "Your next message restarts the agent. This conversation is kept." });
}

export function useAgentCommands() {
  const enabled = () => {
    const chat = currentChat();
    return chat !== null && findThread(chat) !== undefined;
  };
  registerCommands([
    {
      id: "thread.subagents",
      title: "Show subagents",
      icon: "bot",
      keywords: ["agents", "lineage", "delegated", "children", "panel"],
      enabled,
      run: () => openSurface("subagents"),
    },
    {
      id: "thread.restartAgent",
      title: "Restart agent session",
      icon: "rotate-ccw",
      keywords: ["reset", "reload", "skills", "plugins", "mcp"],
      enabled,
      run: () => void attempt("Could not restart the agent session", restart()),
    },
  ]);
}
