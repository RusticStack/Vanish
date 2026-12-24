// Gives a thread to another project of its server.
import { computed, Scroll, signal, Text, untracked, View } from "nsh";
import type { ChatRef } from "../../shell/api";
import { Button, cx, Dialog, focusRing, Icon, phone, SearchInput, toast } from "../../ui";
import { sidebarData, type ProjectEntry } from "./data";
import { ProjectBadge } from "./project-badge";

interface Asked {
  chat: ChatRef;
  /** The project chosen at first: where the thread was dropped. */
  to: string | null;
}

const asked = signal<Asked | null>(null);
export const askMove = (chat: ChatRef, to: string | null = null) => asked.set({ chat, to });

/** The projects a query finds, best first. */
export const findProjects = (query: string): ProjectEntry[] =>
  sidebarData().searchProjects(query).flatMap((key) => sidebarData().project(key) ?? []);

const on = (project: ProjectEntry, server: string) => project.members.find((member) => member.server === server);

function Form(props: { asked: Asked }) {
  const { chat, to } = untracked(() => props.asked);
  const filter = signal("");
  const chosen = signal(to);
  const busy = signal(false);
  const problem = signal<string | null>(null);
  const now = untracked(() => sidebarData().details(chat)?.project);
  const found = computed(() => findProjects(filter()).filter((project) => project.key !== now && on(project, chat.server)));
  const target = () => found().find((project) => project.key === chosen());
  const close = () => asked.set(null);
  const move = async () => {
    const member = untracked(() => target() && on(target()!, chat.server));
    if (!member || untracked(busy)) return;
    busy.set(true);
    problem.set(null);
    try {
      await sidebarData().moveToProject(chat, member.id);
      toast({ type: "success", title: "Thread moved" });
      close();
    } catch (error) {
      problem.set(error instanceof Error ? error.message : String(error));
      busy.set(false);
    }
  };
  return (
    <Dialog
      open
      title="Move thread to project"
      description="The conversation stays with the thread. Files stay in their current folder."
      dismissible={!busy()}
      onOpenChange={(open) => !open && close()}
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={busy()} onPress={close} />
          <Button label="Move thread" loading={busy()} disabled={!target()} onPress={() => void move()} />
        </>
      }
    >
      <SearchInput autoFocus placeholder="Search projects…" accessibilityLabel="Search projects" value={filter()} onChange={filter.set} onSubmit={() => void move()} />
      <Scroll keyboardShouldPersistTaps="handled" class="h-56 rounded-lg border border-border p-1" role="radiogroup" accessibilityLabel="Projects">
        <Each of={found()} key={(project) => project.key}>
          {(project) => (
            <View
              class={cx("min-h-9 flex-row items-center gap-2 rounded-md px-2", phone("min-h-12"), chosen() === project().key ? "bg-accent" : "hover:bg-accent", focusRing)}
              role="radio"
              focusable
              accessible
              accessibilityLabel={project().title}
              accessibilityState={{ checked: chosen() === project().key }}
              onPress={() => chosen.set(project().key)}
            >
              <ProjectBadge project={project().key} title={project().title} />
              <Text class="shrink-0 text-sm text-foreground">{project().title}</Text>
              <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{on(project(), chat.server)?.path ?? ""}</Text>
              <If when={chosen() === project().key}><Icon name="check" size="sm" tone="foreground" /></If>
            </View>
          )}
        </Each>
        <If when={found().length === 0}><Text class="px-2 py-2 text-xs text-muted-foreground">No other project on this server</Text></If>
      </Scroll>
      <If when={problem()}>{(text) => <Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="assertive">{text()}</Text>}</If>
    </Dialog>
  );
}

export function MoveDialog() {
  return <If when={asked()}>{(at) => <Form asked={at()} />}</If>;
}
