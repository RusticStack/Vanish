// The chat: rows of a thread, or the empty state of a new one. A placeholder for the
// chat task, which keeps the export.
import { List, Text, View } from "nsh";
import { TextView } from "nsh/base";
import { client, findProject, type ChatProps } from "../../shell/api";

export function Chat(props: ChatProps) {
  return (
    <If
      when={props.chat}
      else={
        <View class="flex-1 items-center justify-end pb-4">
          <Text class="text-center text-3xl text-foreground" role="header">
            {props.projectId ? `What should we build in ${findProject(props.server, props.projectId)?.title ?? "it"}?` : "What should we build?"}
          </Text>
        </View>
      }
    >
      {(chat) => (
        <List each={client().rows(chat())} keyExtractor={(row) => row.key} class="flex-1" contentClass="items-center px-6 py-4">
          {(row) => {
            const text = () => {
              const r = row();
              if (r.kind === "message" || r.kind === "proposedPlan") return r.text;
              if (r.kind === "turnFold") return r.label;
              if (r.kind === "work") return r.entries.map((entry) => entry.label).join("\n");
              return "Working";
            };
            return (
              <View class="w-full max-w-184 py-2">
                <TextView markdown={text()} selectable class="w-full" />
              </View>
            );
          }}
        </List>
      )}
    </If>
  );
}
