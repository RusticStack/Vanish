// Workflows: the runs and what they ask, and the files that define them.
import { cleanup, Text, untracked, View } from "nsh";
import { client, localKey, navigate, openSurface, type PanelProps } from "../../shell/api";
import { openWebLink } from "../../shell/browser";
import { Button, EmptyState, ScrollArea } from "../../ui";
import { workflows, type RunList } from "./data";
import { File, Files } from "./files";
import { Inbox } from "./inbox";
import { Notice } from "./parts";
import { Run } from "./run";
import { list, place, server, serverLabel } from "./state";

export { WorkflowsBar } from "./bar";

const GUIDE = "https://github.com/RusticStack/Vanish/blob/main/docs/user/workflows.md";

const definitions = () => place.set({ name: "files", everywhere: false });

/** The runs of a server, or why there are none to show. */
function Runs(props: { server: string; list: RunList }) {
  const facts = () => props.list.facts();
  const waits = () => facts().state !== "shown";
  const why = () => {
    if (facts().state === "off") return "off";
    if (waits() && facts().away) return "away";
    if (waits() && facts().error) return "error";
    return facts().state === "shown" && facts().empty ? "empty" : "runs";
  };
  return (
    <View class="min-h-0 flex-1">
      <If when={facts().problem}>
        <Notice title="A workflow file has a problem." text="The last version that did keeps running.">
          <Button size="xs" variant="outline" label="Open the file" onPress={definitions} />
        </Notice>
      </If>
      <If when={!waits() && facts().away}>
        <Notice title={`${serverLabel(props.server)} is not connected.`} text="Its runs go on when it is back." />
      </If>
      <Each of={[why()]} key={(state) => state}>
        {(state) => {
          switch (untracked(state)) {
            case "off":
              return (
                <EmptyState
                  icon="workflow"
                  title="Workflows are off"
                  description="Turn them on for this server in Settings → Labs."
                  actions={<Button size="sm" variant="outline" label="Open Labs" onPress={() => navigate({ name: "settings", page: "labs" })} />}
                />
              );
            case "away":
              return <EmptyState icon="workflow" title={`${serverLabel(props.server)} is not connected`} description="Its workflows show again when it reconnects. Pick another environment to see its runs." />;
            case "error":
              return <EmptyState icon="workflow" title="Could not load workflow runs" description={facts().error ?? ""} />;
            case "empty":
              return (
                <EmptyState
                  icon="workflow"
                  title="No workflow runs yet"
                  description="A workflow ties agents, code, schedules and questions to you into one run that survives restarts. Write one under Definitions, or ask an agent to."
                  actions={
                    <>
                      <Button size="sm" variant="outline" icon="file-code" label="Definitions" onPress={definitions} />
                      <Button size="sm" variant="ghost" icon="external-link" label="Read the guide" onPress={() => void openWebLink(GUIDE)} />
                    </>
                  }
                />
              );
            default:
              return <Inbox server={props.server} list={props.list} />;
          }
        }}
      </Each>
    </View>
  );
}

function Everywhere() {
  return (
    <ScrollArea contentClass="w-full max-w-3xl gap-8 self-center p-6">
      <Each of={client().connections()} key={(connection) => connection.server}>
        {(connection) => {
          const { server: on } = untracked(connection);
          const runs = workflows.list(on);
          return (
            <View class="gap-2" role="group" accessibilityLabel={connection().label}>
              <Text class="text-sm font-semibold text-foreground" role="header">
                {connection().label}
              </Text>
              <Files server={on} list={runs} grouped />
            </View>
          );
        }}
      </Each>
    </ScrollArea>
  );
}

function Server(props: { server: string }) {
  const on = untracked(() => props.server);
  const runs = workflows.list(on);
  list.set(runs);
  cleanup(() => {
    if (untracked(list) === runs) list.set(null);
    runs.forgetAnswers();
  });
  const shown = () => {
    const at = place();
    if (at.name === "file") return `file:${at.file}`;
    return at.name === "files" ? (at.everywhere ? "everywhere" : "files") : "runs";
  };
  return (
    <Each of={[shown()]} key={(at) => at}>
      {() => {
        const at = untracked(place);
        if (at.name === "file") return <File server={on} list={runs} name={at.file} />;
        if (at.name === "runs") return <Runs server={on} list={runs} />;
        return at.everywhere ? (
          <Everywhere />
        ) : (
          <ScrollArea>
            <Files server={on} list={runs} />
          </ScrollArea>
        );
      }}
    </Each>
  );
}

export function WorkflowsPage() {
  return (
    <View class="min-h-0 flex-1 border-t border-border" role="region" accessibilityLabel="Workflows">
      <Each of={server() === null ? [] : [server()!]} key={(on) => on}>
        {(on) => <Server server={untracked(on)} />}
      </Each>
      <If when={server() === null}>
        <EmptyState icon="workflow" title="No server is connected" description="Add one in Settings to see its workflows." />
      </If>
    </View>
  );
}

/** One run in the right panel of a chat. */
export function WorkflowRunPanel(props: PanelProps) {
  const on = () => props.chat?.server ?? client().connections()[0]?.server ?? localKey();
  return (
    <Each of={props.surface.resource ? [{ server: on(), run: props.surface.resource }] : []} key={(at) => `${at.server}\n${at.run}`}>
      {(at) => <Run server={at().server} run={at().run} onOpenRun={(run, title) => openSurface("workflow-run", { resource: run, title })} />}
    </Each>
  );
}
