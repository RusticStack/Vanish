// A mistake in keybindings.json is said when it is made, not only on the settings page.
import { cleanup } from "nsh";
import { Keybindings, Live } from "vanish-native";
import { dismissToast, toast } from "../../ui";
import { localKey } from "../client";
import { attempt } from "../live";
import { navigate } from "../navigation";

const ID = "keybindings-problems";

/** Call once in the main window. */
export function useKeybindingProblems() {
  if (Live.fixtures()) return;
  const server = localKey();
  let told = "";
  const look = () => {
    const problems = Keybindings.now(server)?.problems ?? [];
    const text = problems.join("\n");
    if (text === told) return;
    told = text;
    if (!text) return dismissToast(ID);
    toast({
      id: ID,
      type: "warning",
      title: problems.length === 1 ? "A shortcut in keybindings.json is ignored" : `${problems.length} problems in keybindings.json`,
      description: problems[0],
      timeout: 0,
      actions: [
        { label: "Open file", onPress: () => void attempt("Could not open keybindings.json", Keybindings.open(server)) },
        { label: "Show shortcuts", onPress: () => navigate({ name: "settings", page: "keybindings" }) },
      ],
    });
  };
  look();
  cleanup(Keybindings.onChange(server, look));
}
