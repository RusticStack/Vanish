// "Go to file": the chat's project by file name.
import { computed, effect, signal, Text, untracked, View } from "nsh";
import { Files, type FoundPath } from "vanish-native";
import { cx, fileIcon, Icon, Marked, SearchPalette } from "../../ui";
import { currentChat, findProject } from "../../shell/api";
import { openFile, projectFolder, workspaceOf } from "./open";
import { fileName, parentOf } from "./paths";

const WAIT = 120;

export function FilePicker(props: { open: boolean; onClose: () => void }) {
  const query = signal("");
  const found = signal<readonly FoundPath[]>([]);
  const more = signal(false);
  const problem = signal<string | null>(null);
  const searching = signal(false);
  const at = computed(() => (props.open ? projectFolder(workspaceOf(currentChat())) : null));
  const byPath = computed(() => new Map(found().map((entry) => [entry.path, entry])));

  let asked = 0;
  const search = async () => {
    const place = untracked(at);
    const request = ++asked;
    if (!place) return void searching.set(false);
    searching.set(true);
    try {
      const result = await Files.find(place.server, place.folder, untracked(query));
      if (request !== asked) return;
      problem.set(null);
      more.set(result.more);
      found.set(result.entries.filter((entry) => !entry.folder));
    } catch (error) {
      if (request !== asked) return;
      found.set([]);
      problem.set(error instanceof Error ? error.message : String(error));
    }
    searching.set(false);
  };
  let timer: number | null = null;
  const later = (wait: number) => {
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => void search(), wait);
  };
  effect(() => {
    if (!props.open) return;
    untracked(() => {
      query.set("");
      found.set([]);
      later(0);
    });
    return () => {
      asked++;
      if (timer !== null) clearTimeout(timer);
    };
  });

  const title = () => {
    const place = at();
    return place ? (findProject(place.server, place.projectId)?.title ?? fileName(place.folder)) : "Files";
  };
  const empty = () => {
    if (!at()) return "Open a project to search its files.";
    return problem() ?? (query().trim() ? "No matching files." : "No files found.");
  };
  return (
    <SearchPalette
      open={props.open}
      title="File picker"
      placeholder="Search files…"
      query={query()}
      onQueryChange={(text) => {
        query.set(text);
        searching.set(true);
        later(WAIT);
      }}
      items={found().map((entry) => ({ id: entry.path, label: entry.path, group: title() }))}
      loading={searching()}
      empty={empty()}
      action="Open file"
      status={
        <If when={more() && query().trim() !== ""}>
          <Text class="px-4 pb-2 text-xs text-muted-foreground">More matches available. Refine your search.</Text>
        </If>
      }
      renderItem={(path) => {
        // A row stays while the text it answers grows.
        const entry = computed(() => byPath().get(path));
        const hits = () => entry()?.hits ?? [];
        const name = path.lastIndexOf("/") + 1;
        return (
          <View class="min-w-0 flex-1 flex-row items-center gap-2">
            <Icon name={fileIcon(path)} size="sm" />
            <Marked class={cx("shrink-0 text-sm", entry()?.ignored ? "text-muted-foreground" : "text-popover-foreground")} text={fileName(path)} hits={hits().filter((hit) => hit >= name).map((hit) => hit - name)} />
            <Marked class="min-w-0 flex-1 truncate text-xs text-muted-foreground" text={parentOf(path)} hits={hits().filter((hit) => hit < name - 1)} />
          </View>
        );
      }}
      onSelect={(path) => {
        // The rows on screen answer an older text while the one that is typed now is searched.
        if (untracked(searching)) return;
        props.onClose();
        void openFile(untracked(currentChat), path, { in: "panel", exact: true });
      }}
      onClose={props.onClose}
    />
  );
}
