import { signal, Text, View, type JSX } from "nsh";
import {
  AlertDialog, Avatar, Badge, Button, Calendar, Card, Checkbox, CodeBlock, Combobox, ContextMenu, Dialog, EmptyState,
  Field, Icon, Input, Kbd, ListRow, Menu, Popover, Progress, ProjectIcon, RadioGroup, ScrollArea, SearchInput,
  SectionHeader, Select, SettingsGroup, SettingsRow, Sheet, Skeleton, Slider, Spinner, Split, SplitPanel, Switch, Table,
  Tabs, toast, Tree, type ButtonSize, type ButtonVariant, type MenuEntry,
} from "./index";
import { icons, type IconName } from "./icons";

const buttonVariants: ButtonVariant[] = ["default", "secondary", "outline", "ghost", "ghost-muted", "destructive", "destructive-outline", "ghost-destructive", "ghost-warning", "link"];
const buttonSizes: ButtonSize[] = ["micro", "xs", "compact", "sm", "default", "lg", "xl"];

const fruit = [
  { value: "one", label: "Claude Code", icon: "bot" as const },
  { value: "two", label: "Codex", icon: "square-terminal" as const, description: "With a second line" },
  { value: "three", label: "Antigravity", disabled: true },
];

const menuItems: MenuEntry[] = [
  { label: "Rename", icon: "pencil", keys: "f2" },
  { label: "Pinned", checked: true },
  { label: "Move to", icon: "folder", items: [{ label: "Inbox" }, { label: "Archive" }] },
  { label: "Unavailable", disabled: true },
  "separator",
  { label: "Delete", icon: "trash-2", destructive: true },
];

function Section(props: { title: string; children: JSX.Element }) {
  return (
    <View class="gap-2 border-b border-border pb-5">
      <Text class="text-sm font-semibold text-foreground" role="header">
        {props.title}
      </Text>
      {props.children}
    </View>
  );
}

const Line = (props: { children: JSX.Element }) => <View class="flex-row flex-wrap items-center gap-2">{props.children}</View>;

/** Every control in every state. Development builds only. */
export function Gallery(props: { section?: string }) {
  const text = signal("");
  const choice = signal<string | null>("one");
  const tab = signal("first");
  const on = signal(true);
  const checked = signal(true);
  const radio = signal("a");
  const level = signal(40);
  const open = signal<"dialog" | "alert" | "sheet" | null>(null);
  const folded = signal(true);
  const expanded = signal(["src"]);
  const row = signal("b");
  const close = () => open.set(null);
  const show = (name: string) => !props.section || props.section === name;
  return (
    <ScrollArea class="flex-1" contentClass="gap-5 p-5">
      <If when={show("buttons")}>
        <Section title="Button">
          <Line>
            <Each of={buttonVariants} key={(v) => v}>
              {(variant) => <Button variant={variant()} label={variant()} />}
            </Each>
          </Line>
          <Line>
            <Each of={buttonSizes} key={(s) => s}>
              {(size) => <Button variant="outline" size={size()} label={size()} icon="plus" />}
            </Each>
            <Button variant="outline" size="icon" icon="settings" accessibilityLabel="Settings" hint="Settings" keys="mod+," />
            <Button variant="ghost" size="icon-sm" icon="search" accessibilityLabel="Search" />
            <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close" />
          </Line>
          <Line>
            <Button label="Disabled" disabled />
            <Button label="Loading" loading />
            <Button variant="ghost" label="Selected" selected />
            <Button variant="outline" label="Menu" trailingIcon="chevron-down" />
          </Line>
        </Section>
      </If>
      <If when={show("fields")}>
        <Section title="Input, Textarea, Select, Combobox">
          <Line>
            <Input accessibilityLabel="Name" placeholder="Name" value={text()} onChange={text.set} class="w-60" />
            <SearchInput accessibilityLabel="Search" placeholder="Search" class="w-60" />
            <Input accessibilityLabel="Invalid" defaultValue="not a port" invalid class="w-40" />
            <Input accessibilityLabel="Disabled" defaultValue="Disabled" disabled class="w-40" />
          </Line>
          <Input accessibilityLabel="Notes" placeholder="Several lines" multiline class="w-90" />
          <Field label="Branch" help="Created from the current one." class="w-90">
            <Input accessibilityLabel="Branch" defaultValue="feat/gallery" />
          </Field>
          <Line>
            <Select accessibilityLabel="Provider" options={fruit} value={choice()} onChange={choice.set} />
            <Select accessibilityLabel="Empty provider" options={fruit} value={null} placeholder="Choose" size="compact" variant="ghost" onChange={choice.set} />
            <Combobox accessibilityLabel="Model" options={fruit} value={choice()} placeholder="Find a model" onChange={choice.set} />
          </Line>
        </Section>
      </If>
      <If when={show("toggles")}>
        <Section title="Switch, Checkbox, Radio, Slider, Tabs">
          <Line>
            <Switch accessibilityLabel="On" checked={on()} onChange={on.set} />
            <Switch accessibilityLabel="Off" checked={false} />
            <Switch accessibilityLabel="Small" size="sm" checked />
            <Switch accessibilityLabel="Disabled" checked disabled />
            <Checkbox label="Checked" checked={checked()} onChange={checked.set} />
            <Checkbox label="Unchecked" checked={false} />
            <Checkbox label="Mixed" checked={false} indeterminate />
            <Checkbox label="Disabled" checked disabled />
          </Line>
          <RadioGroup
            accessibilityLabel="Mode"
            axis="horizontal"
            value={radio()}
            onChange={radio.set}
            options={[{ value: "a", label: "First" }, { value: "b", label: "Second" }, { value: "c", label: "Disabled", disabled: true }]}
          />
          <Slider accessibilityLabel="Level" value={level()} onChange={level.set} class="w-80" />
          <Tabs accessibilityLabel="Views" tabs={[{ value: "first", label: "Changes", icon: "file-diff" }, { value: "second", label: "Files" }, { value: "third", label: "Off", disabled: true }]} value={tab()} onChange={tab.set} />
          <Tabs accessibilityLabel="Density" variant="segmented" tabs={[{ value: "first", label: "Split" }, { value: "second", label: "Stacked" }]} value={tab()} onChange={tab.set} />
        </Section>
      </If>
      <If when={show("overlays")}>
        <Section title="Menu, Context menu, Popover, Tooltip, Dialog, Alert, Sheet, Toast">
          <Line>
            <Menu trigger={<Button variant="outline" label="Menu" trailingIcon="chevron-down" />} items={menuItems} />
            <ContextMenu
              items={menuItems}
              trigger={
                <View class="rounded-lg border border-dashed border-input px-3 py-1.5">
                  <Text class="text-sm text-muted-foreground">Right click here</Text>
                </View>
              }
            />
            <Popover trigger={<Button variant="outline" label="Popover" />} width="sm">
              <Text class="text-sm">Content beside its trigger.</Text>
            </Popover>
            <Button variant="outline" label="Tooltip" hint="Toggle terminal" keys="mod+j" />
            <Button variant="outline" label="Dialog" onPress={() => open.set("dialog")} />
            <Button variant="outline" label="Alert" onPress={() => open.set("alert")} />
            <Button variant="outline" label="Sheet" onPress={() => open.set("sheet")} />
            <Button variant="outline" label="Toast" onPress={() => toast({ type: "success", title: "Branch created", description: "feat/gallery is checked out." })} />
            <Button variant="outline" label="Error toast" onPress={() => toast({ type: "error", title: "Could not push", description: "The remote rejected it.", actions: [{ label: "Retry", onPress: () => {} }] })} />
          </Line>
          <Dialog
            open={open() === "dialog"}
            onOpenChange={(value) => open.set(value ? "dialog" : null)}
            title="Rename thread"
            description="The new name shows in the sidebar."
            footer={
              <>
                <Button variant="outline" label="Cancel" onPress={close} />
                <Button label="Rename" onPress={close} />
              </>
            }
          >
            <Input accessibilityLabel="Thread name" defaultValue="Port the shell" />
          </Dialog>
          <AlertDialog open={open() === "alert"} title="Delete thread?" description="This cannot be undone." confirmLabel="Delete" confirmVariant="destructive" onConfirm={close} onCancel={close} />
          <Sheet open={open() === "sheet"} onOpenChange={(value) => open.set(value ? "sheet" : null)} title="Details">
            <EmptyState icon="panel-right" title="Nothing here" />
          </Sheet>
        </Section>
      </If>
      <If when={show("display")}>
        <Section title="Badge, Kbd, Spinner, Progress, Skeleton, Avatar">
          <Line>
            <Badge label="default" />
            <Badge label="secondary" variant="secondary" />
            <Badge label="outline" variant="outline" />
            <Badge label="destructive" variant="destructive" />
            <Badge label="error" variant="error" />
            <Badge label="info" variant="info" />
            <Badge label="success" variant="success" icon="check" />
            <Badge label="warning" variant="warning" icon="triangle-alert" />
            <Badge label="3" size="sm" variant="secondary" />
            <Badge label="control" size="control" variant="outline" />
          </Line>
          <Line>
            <Kbd keys="mod+k" />
            <Kbd keys="mod+shift+f" variant="outline" />
            <Kbd label="Esc" />
            <Spinner size="sm" />
            <Spinner />
            <Spinner size="lg" tone="muted" />
          </Line>
          <Progress accessibilityLabel="Download" value={level()} class="w-80" />
          <Progress accessibilityLabel="Waiting" class="w-80" />
          <Line>
            <Skeleton class="h-4 w-40" />
            <Skeleton shape="pill" class="size-8" />
            <Skeleton shape="card" class="h-12 w-56" />
          </Line>
          <Line>
            <Avatar name="Ada Lovelace" />
            <Avatar name="Grace Hopper" size="lg" />
            <ProjectIcon name="harbor api" />
            <ProjectIcon name="paper-lantern" size="md" />
            <ProjectIcon name="tools" size="lg" icon="wrench" />
          </Line>
        </Section>
      </If>
      <If when={show("data")}>
        <Section title="Card, Settings, Section header, List row, Tree, Table">
          <Line>
            <Card title="Usage" description="This week" class="w-70" footer={<Button size="sm" variant="outline" label="Details" />}>
              <Text class="text-sm text-muted-foreground">A raised block of related things.</Text>
            </Card>
            <View class="w-70 gap-1 rounded-xl border border-border bg-sidebar p-2">
              <SectionHeader label="Pinned" open={folded()} onToggle={() => folded.set(!folded())} />
              <If when={folded()}>
                <ListRow surface="sidebar" icon="message-square" title="Fix flaky test" subtitle="harbor-api" selected={row() === "a"} onPress={() => row.set("a")} trailing={<Text class="text-xs text-sidebar-muted-foreground">2h</Text>} />
                <ListRow surface="sidebar" icon="message-square" title="A very long thread title that has to be cut off at the end of the row" size="compact" selected={row() === "b"} onPress={() => row.set("b")} />
              </If>
              <SectionHeader label="Recent" />
            </View>
          </Line>
          <SettingsGroup title="General" description="Settings of this device." class="w-150">
            <SettingsRow title="Restore window size" description="Open where it was closed.">
              <Switch accessibilityLabel="Restore window size" checked={on()} onChange={on.set} />
            </SettingsRow>
            <SettingsRow title="Provider">
              <Select accessibilityLabel="Default provider" options={fruit} value={choice()} onChange={choice.set} />
            </SettingsRow>
          </SettingsGroup>
          <View class="h-40 w-90 rounded-lg border border-border">
            <Tree
              accessibilityLabel="Files"
              expanded={expanded()}
              onExpandedChange={expanded.set}
              items={[{ id: "src", label: "src", children: [{ id: "src/app.ts", label: "app.ts" }, { id: "src/lib.rs", label: "lib.rs" }] }, { id: "readme", label: "README.md" }]}
            />
          </View>
          <View class="h-40 w-150 rounded-lg border border-border">
            <Table
              accessibilityLabel="Branches"
              rowKey={(branch) => branch.name}
              rows={[{ name: "main", ahead: "0" }, { name: "feat/gallery", ahead: "3" }, { name: "fix/scroll", ahead: "1" }]}
              selected="feat/gallery"
              columns={[
                { key: "name", header: "Branch", text: (branch: { name: string; ahead: string }) => branch.name },
                { key: "ahead", header: "Ahead", width: 80, align: "end", text: (branch: { name: string; ahead: string }) => branch.ahead },
              ]}
            />
          </View>
        </Section>
      </If>
      <If when={show("more")}>
        <Section title="Empty state, Split, Calendar, Code block, Icons">
          <View class="h-48 w-150 rounded-lg border border-dashed border-border">
            <EmptyState icon="folder" title="No projects" description="Add a folder to start." actions={<Button label="Add project" icon="plus" />} />
          </View>
          <View class="h-24 w-150 rounded-lg border border-border">
            <Split>
              <SplitPanel size={200} minSize={120}>
                <View class="flex-1 items-center justify-center">
                  <Text class="text-sm text-muted-foreground">Drag the edge</Text>
                </View>
              </SplitPanel>
              <SplitPanel>
                <View class="flex-1 items-center justify-center">
                  <Text class="text-sm text-muted-foreground">Rest</Text>
                </View>
              </SplitPanel>
            </Split>
          </View>
          <Calendar value="2026-12-23" />
          <CodeBlock language="rust" code={'fn main() {\n    println!("hello");\n}'} class="w-150" />
          <Line>
            <Each of={Object.keys(icons) as IconName[]} key={(name) => name}>
              {(name) => <Icon name={name()} />}
            </Each>
          </Line>
        </Section>
      </If>
    </ScrollArea>
  );
}
