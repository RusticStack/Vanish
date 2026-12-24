// Several chats at once: the head of the list while some are selected.
import { computed } from "nsh";
import { Button, Menu } from "../../ui";
import { act } from "../sidebar/actions";
import { threadEntries } from "../sidebar/menus";
import { chosen, clearSelection, firstSelected, selectionSize } from "../sidebar/state";

export { clearSelection, selectionSize };

export function SelectionActions() {
  const row = computed(firstSelected);
  const chats = () => (row() ? chosen({ server: row()!.server, thread: row()!.thread }) : []);
  return (
    <>
      <Button variant="ghost" size="icon" icon="circle-check" accessibilityLabel="Settle them" onPress={() => void act(chats(), { verb: "settle" })} />
      <Menu
        align="end"
        items={row() ? threadEntries(row()!) : []}
        trigger={<Button variant="ghost" size="icon" icon="ellipsis" accessibilityLabel="Actions for the selected chats" />}
      />
    </>
  );
}
