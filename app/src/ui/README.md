# Building a screen

Each screen belongs to one folder, `src/features/<name>/`. Change only that folder, and several people or agents can work at once. A feature never imports another feature; what it needs from the app comes from two places: `../../ui` (the controls below) and `../../shell/api`.

| Folder | What the shell mounts (keep these exports) | Where |
| --- | --- | --- |
| `sidebar` | `Sidebar()` | the sidebar, between its header and footer |
| `chat` | `Chat(props: ChatProps)` | the main area and side chats |
| `composer` | `Composer(props: ChatProps)` | under the chat |
| `thread-panel` | `ThreadPanel({ chat })` | the card over the chat's top right |
| `terminal` | `TerminalPanel(props: PanelProps)`, `TerminalDrawer({ chat })` | right panel; drawer |
| `diff`, `files`, `preview`, `device`, `subagents` | `DiffPanel`, `FilesPanel`, `PreviewPanel`, `DevicePanel`, `SubagentsPanel` `(props: PanelProps)` | right panel |
| `workflows` | `WorkflowsPage()`, `WorkflowRunPanel(props: PanelProps)` | main area; right panel |
| `usage` | `UsagePage()` | main area |
| `settings` | one file per page, `<page>.tsx`; `index.tsx` already maps them all | main area |

A feature may add files, tests and data of its own inside its folder, and never edits another feature. The rest is shared: change `src/ui` or `src/shell` only by a small addition your screen needs, leave `App.tsx`, `nsh.json`, `theme.json` and `src/fixtures` alone, and name every such change in your report. The agents' task rules (`SCREENS.md` in the audit folder) come first.

## What the shell gives you (`../../shell/api`)

| For | Use |
| --- | --- |
| Server data | `client()`: `projects()`, `connections()`, `threads.keys()`, `threads.row(key)`, `findThread(chat)` and its commands. Keep no copy of what it returns |
| A command | `await attempt("Could not rename the thread", client().renameThread(chat, title))`: false when it failed, and a notice said why |
| Data only your area needs | a module of your own in `ext/vanish-native` (its README has one example of each kind), turned into signals by `liveValue`, `liveList` and `liveText`; invented data for tests in your folder |
| Where the app is | `route()`, `currentChat()`, `navigate()`, `goBack()` |
| Right panel and drawer | `openSurface(kind, { resource, title })`, `closeSurface`, `setTerminalOpen` |
| A named action (palette, menu, shortcut) | `registerCommands([{ id, title, icon, run, enabled }])` in your component; it lasts while the component does. Use the ids of the original's shortcuts and the key works by itself; `shortcutFor(id)` gives its text |
| Shortcut conditions | `provideKeyContext("terminalFocus", area.focused)` with `const area = focusWithin()` |
| F6 between areas | `registerRegion("chat", () => ref?.focus())` |
| Questions | `await confirm({ title, confirmLabel, destructive })`, `await prompt({ title, label })` |
| Notices | `toast(...)` from `../../ui`; `notify(chat, title, body)` for the system |
| Device settings | `setting(key)`, `setSetting(key, value)` (the keys are in `src/shell/settings.ts`) |
| Text being typed | `draft(key)`, `setDraft(key, text)`: saved as typed |
| Pull request state | `<PullRequestBadge pullRequest={thread.pullRequest} />` |

The shell already puts each feature in its own error boundary and loading fallback. A panel is mounted only while it is shown, so what must survive (scroll place, open folders) lives in a signal at module level, keyed by chat.

## Checking your screen

A test beside your code, `src/features/<name>/<name>.test.tsx`:

```ts
import { open, test } from "nsh/test";

test("the page shows", async () => {
  const app = await open("../../../App.tsx", {
    platform: "windows", width: 1100, height: 780,
    storage: { "vanish.settings": JSON.stringify({ introSeen: true }) },
  });
  await app.press("label:Usage");
  await app.waitFor("role:header[Usage]");
});
```

`nsh test src/features/<name>/<name>.test.tsx` runs it headless (a folder as the argument is taken for an app and fails); a plain `nsh test` finds it too. For pictures, call `app.screenshot("C:/.../shot.png")` in a test of your own and run it with `--target windows --headless`: the real Windows drawing, with nothing on screen and no keyboard taken (set `VANISH_LOG_DIR` to a scratch folder for such runs). On the shared PC run every build and test through `bash C:/dev-overflow/vanish-target/slot.sh`, one command per call. `nsh` writes into `app/.nsh`, so two runs in one checkout may disturb each other: use your own worktree where you can, with its own `CARGO_TARGET_DIR`.

# Controls

Import from `../../ui`. Screens use these and add no styled controls of their own; `class` is for layout (margins, width) only. See `DESIGN.md` for tokens and states, and the gallery (`gallery.open` in the command palette, development builds) for every state. Lists longer than a screen go in NSH's `List`.

| Control | What it is for | Example |
| --- | --- | --- |
| `Button` | Actions; variants default, secondary, outline, ghost, ghost-muted, destructive(-outline), ghost-destructive, ghost-warning, link; sizes micro to xl and icon sizes | `<Button variant="outline" icon="plus" label="Add" hint="Add project" keys="mod+o" onPress={add} />` |
| `Input` | One line, or with `multiline` several | `<Input accessibilityLabel="Name" value={name()} onChange={name.set} onSubmit={save} />` |
| `SearchInput` | A field with the search icon | `<SearchInput accessibilityLabel="Search" placeholder="Search" onChange={query.set} />` |
| `Field` | Caption, control, help or error | `<Field label="Branch" error={error()}><Input accessibilityLabel="Branch" /></Field>` |
| `Select` | One of a short list | `<Select accessibilityLabel="Provider" options={[{value:"codex",label:"Codex"}]} value={v()} onChange={v.set} />` |
| `Combobox` | One of a long list, filtered by typing | `<Combobox accessibilityLabel="Model" options={models()} value={v()} onChange={v.set} />` |
| `Menu` | Actions under a button; `items` are lines, `"separator"`, submenus | `<Menu trigger={<Button label="More" />} items={[{label:"Rename",icon:"pencil",onSelect:rename}]} />` |
| `ContextMenu` | The same on right click | `<ContextMenu trigger={row} items={items} />` |
| `CommandPalette` | Search over things to do (the shell's palette uses it; a file picker can) | `<CommandPalette open={open()} items={found()} query={query()} onQueryChange={query.set} placeholder="Open a file…" onSelect={choose} onClose={close} />`: it shows the items as they are, the caller searches |
| `SearchPalette` | A search the app answers itself, in the palette's place (file picker, content search) | `<SearchPalette open={open()} title="File picker" query={text()} onQueryChange={search} items={found()} renderItem={row} action="Open file" empty="No matching files." … />` |
| `Popover` | Content beside its trigger | `<Popover trigger={<Button label="Filter" />} width="sm"><Filters /></Popover>` |
| `tooltip` | Hover text for any element (`Button` has `hint`) | `<View tooltip={tooltip("Uncommitted changes")} />` |
| `Dialog` | A task that takes over | `<Dialog open={open()} onOpenChange={open.set} title="Rename" footer={buttons}>…</Dialog>` |
| `AlertDialog` | A question that must be answered (or `await confirm()` from the shell) | `<AlertDialog open title="Delete?" confirmLabel="Delete" confirmVariant="destructive" onConfirm={del} onCancel={close} />` |
| `LargeDialog` | A dialog that fills most of the window, with its own header (the file dialog) | `<LargeDialog open={open()} title="notes.md" onClose={close}>…</LargeDialog>` |
| `Sheet` | A panel from an edge | `<Sheet open={open()} onOpenChange={open.set} title="Details">…</Sheet>` |
| `toast` | A short notice; errors stay until dismissed | `toast({ type: "error", title: "Could not push", actions: [{ label: "Retry", onPress: push }] })` |
| `Tabs` | Switch what an area shows; `variant="segmented"` for two or three values | `<Tabs accessibilityLabel="View" tabs={[{value:"split",label:"Split"}]} value={v()} onChange={v.set} />` |
| `DocumentTabs` | Closable tabs (the right panel, files) | `<DocumentTabs accessibilityLabel="Files" tabs={tabs()} active={id()} onActivate={id.set} onClose={close} />` |
| `Switch` | On or off, at once | `<Switch accessibilityLabel="Wrap lines" checked={wrap()} onChange={wrap.set} />` |
| `Checkbox` | A choice that applies later, or several | `<Checkbox label="Include untracked" checked={all()} onChange={all.set} />` |
| `RadioGroup` | One of a few, all visible | `<RadioGroup accessibilityLabel="Mode" options={[{value:"a",label:"Ask"}]} value={m()} onChange={m.set} />` |
| `ChoiceCards` | One of two to four, each with a mark and a line | `<ChoiceCards accessibilityLabel="Provider" options={[{value:"codex",label:"Codex"}]} value={v()} onChange={v.set} />` |
| `MarkPicker` | A symbol, emoji or letters for a project or group | `<MarkPicker name={title()} value={mark()} problem={problem()} onChange={mark.set} />` |
| `Slider` | A number on a range | `<Slider accessibilityLabel="Size" min={1} max={10} value={n()} onChange={n.set} />` |
| `Badge` | A short state or count; with `onPress` it is a small button | `<Badge label="Failed" variant="error" />` |
| `Kbd` | Key caps | `<Kbd keys="mod+k" />` |
| `Card` | A raised block | `<Card title="Usage" footer={<Button label="Details" />}>…</Card>` |
| `ListRow` | A row of a list; `surface="sidebar"` in the sidebar | `<ListRow title={t().title} subtitle="2h" icon="message-square" selected={on()} onPress={open} />` |
| `Tree`, `TreeRow` | A virtualized tree with keyboard | `<Tree accessibilityLabel="Files" items={items()} expanded={ex()} onExpandedChange={ex.set} onOpen={open} />` |
| `SectionHeader` | A group heading; with `open` it folds | `<SectionHeader label="Settled" open={open()} onToggle={() => open.set(!open())} />` |
| `EmptyState` | Nothing to show, or what failed | `<EmptyState icon="folder" title="No projects" actions={<Button label="Add project" />} />` |
| `Skeleton` | Shape of what is loading | `<Skeleton shape="pill" class="size-8" />` |
| `Spinner` | Work in progress; mount only while working | `<Spinner size="sm" />` |
| `Progress` | 0 to 100, or unknown | `<Progress accessibilityLabel="Download" value={p()} />` |
| `Split`, `SplitPanel` | Resizable panes | `<Split><SplitPanel size={240} minSize={180}>…</SplitPanel><SplitPanel>…</SplitPanel></Split>` |
| `ScrollArea` | Content taller than its box | `<ScrollArea contentClass="p-4">…</ScrollArea>` |
| `Table` | Virtualized rows with columns; `compact` for a panel | `<Table accessibilityLabel="Branches" columns={cols} rows={rows()} rowKey={(r) => r.name} />` |
| `Calendar` | A day or a range | `<Calendar value={day()} onChange={day.set} />` |
| `Avatar` | A person or account | `<Avatar name="Ada Lovelace" size="lg" />` |
| `ProviderIcon` | A provider's own mark (`providerLabels` has the names) | `<ProviderIcon provider="claude" size="sm" />` |
| `ProjectIcon` | A project's mark | `<ProjectIcon name={project.title} />` |
| `SettingsGroup`, `SettingsRow` | A settings page | `<SettingsGroup title="General"><SettingsRow title="Wrap"><Switch … /></SettingsRow></SettingsGroup>` |
| `CodeBlock` | Highlighted code with copy | `<CodeBlock language="rust" code={source} />` |
| `Marked` | One line with the found letters set off | `<Marked text={path} hits={[0, 4]} />` |
| `FindBar` | Find, and with `replacement` also replace, over a text | `<FindBar query={query()} result="3 of 12" onChange={query.set} onNext={next} onPrevious={previous} onClose={close} />` |
| `CommentForm`, `CommentCard` | A comment on lines, being written and written | `<CommentForm range="12 to 18" onCancel={close} onQuote={quote} onSubmit={add} />` |
| `Icon` | A lucide glyph; add one with `node scripts/icon.mjs <name>` | `<Icon name="git-branch" size="sm" tone="muted" />` |
| `CoversWindow` | In the content of a dialog of one's own, so that Escape closes it and does not stop the agent | `<CoversWindow />` |
| `Zoomable` | A picture in a large view: a click, the wheel, a pinch and the keys zoom and move it | `<Zoomable src={src()} name="Shot.png" onError={failed} onStep={step} />` |
| `trackEditable` | Spread on your own editor or terminal so shortcuts know text is being typed | `const editable = trackEditable(); <Editor {...editable} />` |

Text is cut off with the class `truncate` (or `line-clamp-2`); `<Text>` has no `numberOfLines` prop.
