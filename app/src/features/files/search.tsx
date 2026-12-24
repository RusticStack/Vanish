// Search in the contents of the project's files.
import { computed, effect, signal, Text, untracked, View } from "nsh";
import { Files, type TextFound } from "vanish-native";
import { Button, fileIcon, Icon, Marked, SearchPalette, type IconName } from "../../ui";
import { currentChat, findProject } from "../../shell/api";
import { openFile, projectFolder, workspaceOf } from "./open";
import { fileName, parentOf } from "./paths";

const WAIT = 120;
const LONGEST = 256;

export function ContentSearch(props: { open: boolean; onClose: () => void }) {
  const query = signal("");
  const options = signal({ matchCase: false, word: false, regex: false });
  const found = signal<TextFound | null>(null);
  const problem = signal<string | null>(null);
  const searching = signal(false);
  const at = computed(() => (props.open ? projectFolder(workspaceOf(currentChat())) : null));
  const perFile = computed(() => {
    const counts = new Map<string, number>();
    for (const hit of found()?.hits ?? []) counts.set(hit.path, (counts.get(hit.path) ?? 0) + 1);
    return counts;
  });
  const items = computed(() => (found()?.hits ?? []).map((hit, index) => ({ id: String(index), label: `${fileName(hit.path)} line ${hit.line}: ${hit.text}`, group: hit.path })));

  let asked = 0;
  const search = async () => {
    const place = untracked(at);
    const text = untracked(query);
    const request = ++asked;
    if (!place || !text || text.length > LONGEST) {
      found.set(null);
      problem.set(null);
      searching.set(false);
      return;
    }
    searching.set(true);
    const { matchCase, word, regex } = untracked(options);
    try {
      const result = await Files.findText(place.server, place.folder, text, matchCase, word, regex);
      if (request !== asked) return;
      problem.set(result.failure ?? null);
      found.set(result);
    } catch (error) {
      if (request !== asked) return;
      found.set(null);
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
      found.set(null);
      problem.set(null);
      options.set({ matchCase: false, word: false, regex: false });
    });
    return () => {
      asked++;
      searching.set(false);
      if (timer !== null) clearTimeout(timer);
    };
  });

  const project = () => {
    const place = at();
    return place ? (findProject(place.server, place.projectId)?.title ?? fileName(place.folder)) : null;
  };
  const empty = () => {
    if (!at()) return "Open a project to search its files.";
    if (query().length > LONGEST) return `Search is limited to ${LONGEST} characters.`;
    if (!query()) return "Type to search across your project.";
    return problem() ?? "No results found.";
  };
  const status = () => {
    const now = found();
    if (!now || now.hits.length === 0) return "";
    const files = `${now.files} ${now.files === 1 ? "file" : "files"}`;
    return `${now.hits.length}${now.more ? "+" : ""} ${now.hits.length === 1 && !now.more ? "result" : "results"} in ${files}`;
  };
  const Switch = (option: { of: "matchCase" | "word" | "regex"; icon: IconName; label: string }) => (
    <Button
      variant="ghost-muted"
      size="icon-xs"
      icon={option.icon}
      selected={options()[option.of]}
      accessibilityLabel={option.label}
      hint={option.label}
      onPress={() => {
        options.update((now) => ({ ...now, [option.of]: !now[option.of] }));
        later(0);
      }}
    />
  );
  return (
    <SearchPalette
      open={props.open}
      wide
      title={project() ? `Search file contents in ${project()}` : "Search file contents"}
      placeholder={project() ? `Search in ${project()}` : "Search project contents…"}
      query={query()}
      onQueryChange={(text) => {
        query.set(text);
        searching.set(true);
        later(WAIT);
      }}
      items={items()}
      loading={searching()}
      empty={empty()}
      action="Open file"
      options={
        <View class="flex-row">
          <Switch of="matchCase" icon="case-sensitive" label="Match case" />
          <Switch of="word" icon="whole-word" label="Match whole word" />
          <Switch of="regex" icon="regex" label="Use regular expression" />
        </View>
      }
      status={
        <If when={status()}>
          {(text) => (
            <Text class="px-4 py-2 text-xs text-muted-foreground" accessibilityLiveRegion="polite">
              {text()}
            </Text>
          )}
        </If>
      }
      renderGroup={(path) => (
        <View class="min-h-7 flex-row items-center gap-2 px-2">
          <Icon name={fileIcon(path)} size="sm" />
          <Text class="shrink-0 text-xs font-medium text-popover-foreground">{fileName(path)}</Text>
          <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{parentOf(path)}</Text>
          <Text class="text-xs text-muted-foreground tabular-nums">{perFile().get(path) ?? 0}</Text>
        </View>
      )}
      renderItem={(id) => {
        // A row stays for its place in the list, whatever is found there next.
        const hit = computed(() => found()?.hits[Number(id)]);
        return (
          <View class="min-w-0 flex-1 flex-row items-center gap-3">
            <Text class="w-10 text-right font-mono text-xs text-muted-foreground">{hit()?.line}</Text>
            <Marked class="min-w-0 flex-1 truncate font-mono text-xs text-popover-foreground" text={hit()?.text ?? ""} ranges={hit()?.ranges} markClass="bg-primary/25 text-foreground" />
          </View>
        );
      }}
      onSelect={(id) => {
        const hit = untracked(found)?.hits[Number(id)];
        // The rows on screen answer an older text while the one that is typed now is searched.
        if (!hit || untracked(searching)) return;
        props.onClose();
        void openFile(untracked(currentChat), hit.path, { in: "panel", exact: true, line: hit.line, column: hit.column });
      }}
      onClose={props.onClose}
    />
  );
}
