// Sidebar list: search, project scope, new thread and the threads. A placeholder for
// the sidebar task, which keeps the export.
import { List, Text, View } from "nsh";
import { Button, ListRow } from "../../ui";
import { chatKey, client, currentChat, findProject, navigate, PullRequestBadge, sameChat, type Thread } from "../../shell/api";

export function Sidebar() {
  const open = (thread: Thread) => {
    const chat = { server: thread.server, thread: thread.id };
    client().markRead(chat);
    navigate({ name: "chat", chat });
  };
  return (
    <View class="min-h-0 flex-1 gap-1 px-2">
      <Button variant="ghost" size="sm" icon="square-pen" label="New thread" class="justify-start" onPress={() => navigate({ name: "home" })} />
      <List
        each={client().threads()}
        keyExtractor={(thread) => chatKey({ server: thread.server, thread: thread.id })}
        estimatedItemSize={44}
        class="flex-1"
        empty={<Text class="px-2 py-3 text-xs text-sidebar-muted-foreground">No threads yet.</Text>}
      >
        {(thread) => (
          <ListRow
            surface="sidebar"
            icon="message-square"
            title={thread().title}
            subtitle={findProject(thread().server, thread().projectId)?.title ?? "No project"}
            trailing={thread().pullRequest ? <PullRequestBadge pullRequest={thread().pullRequest!} /> : undefined}
            selected={sameChat(currentChat(), { server: thread().server, thread: thread().id })}
            onPress={() => open(thread())}
          />
        )}
      </List>
    </View>
  );
}
