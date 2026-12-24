// Opens the changes of a turn by themselves when it changed much, with the setting for it on.
import { computed, effect, untracked } from "nsh";
import { chatFolder, chatKey, currentChat, findThread, setting, type ChatRef } from "../../shell/api";
import { panelNow } from "../../shell/panels";
import { openNewDiff } from "./open";

const FILES = 3;
const LINES = 50;

export function TurnOpening() {
  const chat = computed(() => (setting("proactivePanelsEnabled") ? currentChat() : null));
  return (
    <Each of={chat() ? [chat()!] : []} key={chatKey}>
      {(shown) => <Follow chat={untracked(shown)} />}
    </Each>
  );
}

function Follow(props: { chat: ChatRef }) {
  const thread = () => findThread(props.chat);
  const folder = chatFolder(
    () => props.chat,
    () => thread()?.projectId ?? null,
    () => props.chat.server,
  );
  const running = computed(() => thread()?.status === "running");
  const newest = computed(() => folder()?.turns[0]);
  let active = false;
  // The run that is watched: the newest turn and the panel as they were when it began.
  let watched: { turn: number; panel: ReturnType<typeof panelNow> } | null = null;
  effect(() => {
    if (!folder()?.ready) return;
    const turn = newest();
    const on = running();
    untracked(() => {
      if (on && !active) watched = { turn: turn?.number ?? 0, panel: panelNow() };
      active = on;
      // Its checkpoint comes a little after its end.
      if (on || !watched || !turn || turn.number <= watched.turn) return;
      const { panel } = watched;
      watched = null;
      if (panelNow() !== panel || (turn.files < FILES && turn.lines < LINES)) return;
      if (panel.open && panel.surfaces.find((surface) => surface.id === panel.active)?.kind === "diff") return;
      openNewDiff(props.chat);
    });
  });
  return null;
}
