// What is inside an archive. Rust loads and unpacks it; here are the folder and the file on screen.
import { computed, signal, Text, untracked, View, type Signal, type ViewRef } from "nsh";
import { Editor } from "nsh/base";
import { ArchiveFile, type ArchiveEntry, type ArchiveInfo, type ArchiveRow } from "vanish-native";
import { Button, fileIcon, Icon, Input, Table, type Column } from "../../ui";
import { codeFont } from "../../shell/api";
import type { Document } from "./documents";
import { ImageView } from "./image";
import { Failed, LoadingFile, Strip } from "./notices";
import { counted, fileName, parentOf, sizeText } from "./paths";

/** Kept with the file, so that coming back shows the same place. */
export interface OpenArchive {
  rust: ArchiveFile;
  /** Null: it is being read. */
  info: Signal<ArchiveInfo | null>;
  /** The folder on screen, empty at the top. */
  folder: Signal<string>;
  /** The file on screen; without `shown` and `problem` it is being unpacked. */
  entry: Signal<{ path: string; shown?: ArchiveEntry; problem?: string } | null>;
}

async function read(archive: OpenArchive, password: string | null) {
  archive.info.set(null);
  archive.info.set(await archive.rust.open(password));
}

function opened(document: Document): OpenArchive {
  if (!document.archive) {
    const rust = new ArchiveFile(document.server, document.folder, document.path);
    document.archive = { rust, info: signal(null), folder: signal(""), entry: signal(null) };
    void read(document.archive, null);
  }
  return document.archive;
}

const columns: readonly Column<ArchiveRow>[] = [
  {
    key: "name",
    header: "Name",
    text: (row) => row.name,
    render: (row) => (
      <View class="w-full flex-row items-center gap-2">
        <Icon name={row().folder ? "folder" : fileIcon(row().name)} tone="muted" />
        <Text class="min-w-0 flex-1 truncate text-xs text-foreground">{row().name}</Text>
      </View>
    ),
  },
  { key: "size", header: "Size", width: 80, align: "end", text: (row) => sizeText(row.bytes) },
  { key: "changed", header: "Modified", width: 112, align: "end", text: (row) => row.changed ?? "-" },
];

export function ArchiveView(props: { document: Document }) {
  const archive = opened(props.document);
  const { rust, info, folder, entry } = archive;
  const ready = computed(() => info()?.phase === "ready");
  const rows = computed(() => (ready() ? rust.list(folder()) : []));
  let back: ViewRef | undefined;
  const show = async (path: string) => {
    entry.set({ path });
    const found = await rust.show(path).then(
      (shown) => ({ path, shown }),
      (problem: unknown) => ({ path, problem: problem instanceof Error ? problem.message : String(problem) }),
    );
    // The user went back, or on to another one.
    if (untracked(entry)?.path === path) entry.set(found);
  };
  const press = (row: ArchiveRow) => {
    if (row.folder) folder.set(row.path);
    else void show(row.path);
    // The row that had the keyboard is gone.
    requestAnimationFrame(() => back?.focus());
  };
  const up = () => (untracked(entry) ? entry.set(null) : folder.set(parentOf(untracked(folder))));
  return (
    <View class="min-h-0 flex-1">
      <If when={ready()}>
        <View class="h-10 flex-row items-center gap-2 border-b border-border/60 px-3">
          <Button
            ref={(ref: ViewRef) => (back = ref)}
            variant="ghost"
            size="icon-xs"
            icon="chevron-left"
            accessibilityLabel={entry() ? "Back to archive" : "Parent folder"}
            hint={entry() ? "Back to archive" : "Parent folder"}
            disabled={!entry() && !folder()}
            onPress={up}
          />
          <Text class="min-w-0 flex-1 truncate text-xs text-foreground">{entry()?.path ?? (folder() || "Archive contents")}</Text>
          <Text class="text-xs text-muted-foreground">{`${counted(info()?.files ?? 0, "entry", "entries")} · ${sizeText(info()?.bytes ?? 0)}`}</Text>
        </View>
      </If>
      <If when={info()} else={<LoadingFile />}>
        {(now) => (
          <If
            when={now().phase === "ready"}
            else={
              <If when={now().phase === "locked"} else={<Failed message={now().message ?? ""} onRetry={() => void read(archive, null)} />}>
                <Password message={now().message ?? ""} onSubmit={(password) => void read(archive, password)} />
              </If>
            }
          >
            <If
              when={entry()}
              else={
                <Table
                  compact
                  accessibilityLabel="Archive entries"
                  columns={columns}
                  rows={rows()}
                  rowKey={(row) => row.path}
                  empty={<Text class="p-6 text-xs text-muted-foreground">This folder is empty.</Text>}
                  onRowPress={press}
                />
              }
            >
              {(open) => (
                <If when={open().shown} else={<If when={open().problem} else={<LoadingFile />}>{(problem) => <Failed message={problem()} />}</If>}>
                  {(shown) => <Entry path={open().path} shown={shown()} />}
                </If>
              )}
            </If>
          </If>
        )}
      </If>
    </View>
  );
}

function Entry(props: { path: string; shown: ArchiveEntry }) {
  return (
    <If
      when={props.shown.image}
      else={
        <View class="min-h-0 flex-1">
          <If when={props.shown.cut}>
            <Strip text="Preview limited to the first 1 MB." />
          </If>
          <Editor
            class="min-h-0 flex-1"
            accessibilityLabel={`Contents of ${fileName(props.path)}`}
            defaultValue={untracked(() => props.shown.text ?? "")}
            language={fileName(props.path)}
            readOnly
            fontSize={codeFont().fontSize}
            fontFamily={codeFont().fontFamily ?? null}
            classes={{ gutter: "pl-2 pr-3", lineNumber: "text-muted-foreground/70", selection: "bg-primary/30" }}
          />
        </View>
      }
    >
      {(url) => <ImageView url={url()} name={fileName(props.path)} />}
    </If>
  );
}

function Password(props: { message: string; onSubmit: (password: string) => void }) {
  const text = signal("");
  const submit = () => untracked(text) && props.onSubmit(untracked(text));
  return (
    <View class="flex-1 items-center justify-center gap-3 p-4">
      <Text class="text-sm text-foreground" role="status" accessibilityLiveRegion="polite">
        {props.message}
      </Text>
      <View class="w-full max-w-xs flex-row gap-2">
        <Input class="min-w-0 flex-1" accessibilityLabel="File password" masked autoFocus value={text()} onChange={text.set} onSubmit={submit} />
        <Button label="Unlock" disabled={!text()} onPress={submit} />
      </View>
    </View>
  );
}
