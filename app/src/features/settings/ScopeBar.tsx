// "Applying settings for [All projects] across [All servers]": whose settings the page shows.
import { Text, View } from "nsh";
import { client, type Project } from "../../shell/api";
import { Select } from "../../ui";
import { scope, setScope } from "./scope";

const ALL = "all";

/** The server a page about one server shows: the chosen one, or the first that answers. */
export const oneServer = () => scope().server ?? (client().connections().find((server) => server.connected) ?? client().connections()[0])?.server;

/** `one` for a page about one server at a time. `projects={false}` when no project may differ. */
export function ScopeBar(props: { projects?: boolean; one?: boolean }) {
  const servers = () => client().connections();
  const projects = () => client().projects().filter((project) => !scope().server || project.server === scope().server || scope().project);
  const several = () => servers().length > 1;
  /** Tells projects of one name apart: by their server, on one server by their folder. */
  const place = (project: Project) => {
    const alike = projects().some((other) => other !== project && other.title === project.title && other.server === project.server);
    return [several() ? label(project.server) : null, alike ? project.path : null].filter(Boolean).join(" · ") || undefined;
  };
  const label = (server: string) => servers().find((entry) => entry.server === server)?.label;
  // Nothing to choose: one server, and settings that are the same in every project.
  const fixed = () => !several() && props.projects === false;
  return (
    <If when={!fixed()}>
      <View class="flex-row flex-wrap items-center gap-2 px-4" role="group" accessibilityLabel="Whose settings these are">
        <Text class="text-sm text-muted-foreground">{props.one ? "Showing" : "Applying settings for"}</Text>
        <If when={!props.one}>
          <If
            when={props.projects === false}
            else={
              <Select
                size="compact"
                class="max-w-64"
                accessibilityLabel="Project"
                value={scope().project ? `${scope().server}/${scope().project}` : ALL}
                options={[
                  { value: ALL, label: "All projects" },
                  ...projects().map((project) => ({
                    value: `${project.server}/${project.id}`,
                    label: project.title,
                    description: place(project),
                  })),
                ]}
                onChange={(value) => {
                  const project = projects().find((entry) => `${entry.server}/${entry.id}` === value);
                  setScope(project ? { server: project.server, project: project.id } : {});
                }}
              />
            }
          >
            <Text class="text-sm text-foreground">all projects</Text>
          </If>
        </If>
        <If when={several()}>
          <View class="flex-row items-center gap-2">
            <Text class="text-sm text-muted-foreground">{props.one ? "the server" : scope().server ? "on" : "across"}</Text>
            <Select
              size="compact"
              class="max-w-64"
              accessibilityLabel="Server"
              value={props.one ? (oneServer() ?? null) : (scope().server ?? ALL)}
              options={[
                ...(props.one ? [] : [{ value: ALL, label: "All servers" }]),
                ...servers().map((server) => ({ value: server.server, label: server.label, description: server.connected ? undefined : server.text })),
              ]}
              onChange={(value) => setScope(value === ALL ? {} : { server: value })}
            />
          </View>
        </If>
      </View>
    </If>
  );
}
