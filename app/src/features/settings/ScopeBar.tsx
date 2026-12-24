// "Applying settings for [All projects] on [All servers]": whose settings the page shows.
import { Text, View } from "nsh";
import { client } from "../../shell/api";
import { Select } from "../../ui";
import { scope, setScope } from "./scope";

const ALL = "all";

/** `oneServer` for a page about one server at a time. `projects={false}` when no project may differ. */
export function ScopeBar(props: { projects?: boolean }) {
  const servers = () => client().connections();
  const projects = () => client().projects().filter((project) => !scope().server || project.server === scope().server || scope().project);
  const several = () => servers().length > 1;
  const label = (server: string) => servers().find((entry) => entry.server === server)?.label;
  return (
    <View class="flex-row flex-wrap items-center gap-2 px-1" role="group" accessibilityLabel="Whose settings these are">
      <Text class="text-sm text-muted-foreground">Applying settings for</Text>
      {props.projects === false ? (
        <Text class="text-sm text-foreground">all projects</Text>
      ) : (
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
              description: several() ? label(project.server) : undefined,
            })),
          ]}
          onChange={(value) => {
            const project = projects().find((entry) => `${entry.server}/${entry.id}` === value);
            setScope(project ? { server: project.server, project: project.id } : {});
          }}
        />
      )}
      {several() ? (
        <View class="flex-row items-center gap-2">
          <Text class="text-sm text-muted-foreground">{scope().server ? "on" : "across"}</Text>
          <Select
            size="compact"
            class="max-w-64"
            accessibilityLabel="Server"
            value={scope().server ?? ALL}
            options={[
              { value: ALL, label: "All servers" },
              ...servers().map((server) => ({ value: server.server, label: server.label, description: server.connected ? undefined : server.text })),
            ]}
            onChange={(value) => setScope(value === ALL ? {} : { server: value })}
          />
        </View>
      ) : null}
    </View>
  );
}
