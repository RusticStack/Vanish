// Says on whatever page the app is that a server cannot read one of its files any more.
import { effect, untracked } from "nsh";
import { attempt, client, navigate } from "../../shell/api";
import { dismissToast, toast } from "../../ui";
import { damagedNotice } from "./damaged-file";
import { serverInText } from "./scope";
import { serverValue } from "./servers";
import { settingsData } from "./source";

/** What was said about each server's settings file, so that a new connection does not say it again. */
const told = new Map<string, string>();

function Watch(props: { server: string }) {
  const { server } = props;
  const { Keybindings, SettingsFile } = settingsData();
  const fault = serverValue(SettingsFile, () => server);
  const keys = serverValue(Keybindings, () => server);
  // Its settings are on defaults for as long as this lasts, so it is told at the start too.
  effect(() => {
    const held = fault();
    const id = damagedNotice(server);
    if (!held) {
      told.delete(server);
      return dismissToast(id);
    }
    if (told.get(server) === held.message) return;
    told.set(server, held.message);
    untracked(() =>
      toast({
        id,
        type: "warning",
        timeout: 0,
        title: `The settings file of ${serverInText(server)} is damaged`,
        description: `${held.message.charAt(0).toUpperCase()}${held.message.slice(1)}. Until it is repaired, this server runs on careful defaults and saves no setting.`,
        actions: [{ label: "Open file", onPress: () => void attempt("Could not open the settings file", SettingsFile.open(server)) }],
      }),
    );
  });
  // One wrong line leaves the others working: told when it happens, and on the page from then on.
  let known: string | null = null;
  effect(() => {
    const state = keys();
    if (!state) return;
    const id = `keybindings-file/${server}`;
    const problems = state.problems.join("\n");
    const before = known;
    known = problems;
    if (problems === "") return dismissToast(id);
    if (before === null || before === problems) return;
    untracked(() =>
      toast({
        id,
        type: "warning",
        timeout: 0,
        title: `Some keybindings of ${serverInText(server)} do not work`,
        description: problems,
        actions: [{ label: "Show", onPress: () => navigate({ name: "settings", page: "keybindings" }) }],
      }),
    );
  });
  return null;
}

export const FileNotices = () => (
  <Each of={client().connections().filter((connection) => connection.connected)} key={(connection) => connection.server}>
    {(connection) => <Watch server={connection().server} />}
  </Each>
);
