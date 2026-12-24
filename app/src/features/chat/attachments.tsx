// The pictures and files of a message.
import { Image, Scroll, signal, Text, View } from "nsh";
import type { ChatFile, ChatPrompt, ChatShot } from "vanish-native";
import { attempt } from "../../shell/api";
import { openAttachment } from "../../shell/files";
import { Button, ContextMenu, cx, fileIcon, FittedImage, Icon, Popover, tooltip } from "../../ui";
import { loading, mediaMenu, save, type Asset } from "./assets";
import { Picture, Playable, show } from "./images";
import { TextButton } from "./parts";
import { once, type ChatView } from "./view";

const assetOf = (file: ChatFile): Asset => ({ kind: "attachment", at: file.id, name: file.name, media: file.kind === "video" || file.kind === "audio" ? file.kind : undefined });

/** The window a picture was taken of, over its lower edge. */
function Shot(props: { shot: ChatShot }) {
  const { shot } = props;
  return (
    <View class="absolute inset-x-0 bottom-0 flex-row items-center gap-1.5 bg-black/65 px-2.5 py-1.5">
      <If
        when={shot.icon}
        else={
          <View class="size-7 shrink-0 items-center justify-center rounded-md bg-white/20">
            <Text class="text-3xs font-medium text-white">{shot.app.slice(0, 1).toUpperCase()}</Text>
          </View>
        }
      >
        {(icon) => <Image src={icon()} class="size-7 shrink-0 rounded-md" />}
      </If>
      <View class="min-w-0 flex-1">
        <Text class="truncate text-2xs font-medium text-white">{shot.app}</Text>
        <Text class="truncate text-3xs text-white/70">{shot.window || "Captured window"}</Text>
      </View>
      <Popover
        width="md"
        padding="compact"
        placement="top"
        trigger={
          <View
            role="button"
            class="size-6 shrink-0 items-center justify-center rounded-md hover:bg-white/16 focus-visible:ring-2 focus-visible:ring-ring"
            accessibilityLabel={shot.read ? "View accessibility data" : "No accessibility data"}
            tooltip={tooltip(shot.read ? "Accessibility data" : "No accessibility data")}
          >
            <Icon name={shot.read ? "type" : "image"} size="xs" class="tint-white/90" />
          </View>
        }
      >
        <View class="gap-2">
          <Text class="text-sm font-medium text-popover-foreground">Accessibility data</Text>
          <If
            when={shot.text}
            else={
              <Text class="text-xs text-muted-foreground">
                {shot.read
                  ? "Structured accessibility elements were included, but they have no readable names or values."
                  : "The app or capture backend did not provide verified accessibility data."}
              </Text>
            }
          >
            {(text) => (
              <Scroll class="max-h-64 rounded-md bg-muted" contentClass="p-2.5">
                <Text class="font-mono text-2xs text-popover-foreground">{text()}</Text>
              </Scroll>
            )}
          </If>
        </View>
      </Popover>
    </View>
  );
}

function Tile(props: { view: ChatView; file: ChatFile; files: readonly ChatFile[]; class: string; alone?: boolean }) {
  const picture = loading(props.view, () => assetOf(props.file));
  return (
    <ContextMenu
      class={cx("overflow-hidden", props.class)}
      items={mediaMenu(props.view, assetOf(props.file))}
      trigger={
        <View
          role="button"
          accessibilityLabel={`Preview ${props.file.name}`}
          class={cx("items-center justify-center focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring", !props.alone && "h-full w-full", props.file.shot && "min-h-20 min-w-52")}
          onPress={() => show(props.view, assetOf(props.file), props.files.map(assetOf))}
        >
          <If when={picture.failed() ? null : picture.src()} else={<Text class="px-2 text-center text-2xs text-muted-foreground/70">{props.file.name}</Text>}>
            {(src) => (
              <If when={props.alone} else={<Image src={src()} class="h-full w-full object-cover" onError={picture.onError} />}>
                <FittedImage src={src()} most={{ width: 320, height: 192 }} class="min-h-6 min-w-6" onError={picture.onError} />
              </If>
            )}
          </If>
          <If when={props.file.shot}>{(shot) => <Shot shot={shot()} />}</If>
        </View>
      }
    />
  );
}

const frame = "self-end rounded-2xl border border-foreground/12 bg-message-surface";

/** One picture in its own shape; several as a collage of one outline. */
function Pictures(props: { view: ChatView; files: readonly ChatFile[] }) {
  const rest = () => props.files.slice(1);
  return (
    <If
      when={props.files.length === 1}
      else={
        <If
          when={props.files.length === 3}
          else={
            <View class={cx(frame, "w-80 flex-row flex-wrap gap-px overflow-hidden")}>
              <Each of={props.files} key={(file) => file.id}>
                {(file, at) => (
                  <Tile
                    view={props.view}
                    file={file()}
                    files={props.files}
                    class={cx("grow", props.files.length === 2 ? "h-48 basis-[49%]" : at() === props.files.length - 1 && at() % 2 === 0 ? "h-24 basis-full" : "h-24 basis-[49%]")}
                  />
                )}
              </Each>
            </View>
          }
        >
          <View class={cx(frame, "h-48 w-80 flex-row gap-px overflow-hidden")}>
            <Tile view={props.view} file={props.files[0]!} files={props.files} class="h-full flex-[3]" />
            <View class="flex-[2] gap-px">
              <Each of={rest()} key={(file) => file.id}>
                {(file) => <Tile view={props.view} file={file()} files={props.files} class="flex-1" />}
              </Each>
            </View>
          </View>
        </If>
      }
    >
      <Tile view={props.view} file={props.files[0]!} files={props.files} class={cx(frame, "min-h-6 min-w-24")} alone />
    </If>
  );
}

/** "PDF · 1.2 MB" */
const about = (file: ChatFile) => {
  if (file.pasted) return file.size;
  const ending = /\.([a-z\d]{1,8})$/i.exec(file.name)?.[1];
  return `${ending ? ending.toUpperCase() : "File"} · ${file.size}`;
};

/** The files of an answered question, small. */
export function AnswerFiles(props: { view: ChatView; files: readonly ChatFile[] }) {
  const pictures = () => props.files.filter((file) => file.kind === "image");
  return (
    <View class="flex-row flex-wrap items-center gap-2 pl-3">
      <Each of={props.files} key={(file) => file.id}>
        {(file) => (
          <If when={file().kind === "image"} else={<TextButton class="max-w-60" tone="foreground" label={file().name} hint={about(file())} onPress={() => openFileOf(props.view, file())} />}>
            <Picture view={props.view} asset={assetOf(file())} beside={pictures().map(assetOf)} most={{ width: 128, height: 80 }} class="rounded-sm" />
          </If>
        )}
      </Each>
    </View>
  );
}

function openFileOf(view: ChatView, file: ChatFile) {
  if (file.kind === "file") openAttachment(file.id, file.name);
  else show(view, assetOf(file));
}

function Card(props: { view: ChatView; file: ChatFile }) {
  const busy = signal(false);
  const download = async () => {
    if (once(busy)) return;
    busy.set(true);
    await attempt(`Could not download ${props.file.name}`, save(props.view, assetOf(props.file)));
    busy.set(false);
  };
  return (
    <View class="w-64 flex-row items-center gap-3 rounded-2xl bg-message-surface py-2 pl-2 pr-1" tooltip={tooltip(props.file.name)}>
      <View
        role="button"
        class="group min-w-0 flex-1 flex-row items-center gap-3 rounded-lg focus-visible:ring-2 focus-visible:ring-ring"
        accessibilityLabel={`${props.file.kind === "audio" ? "Play" : "Preview"} ${props.file.name}`}
        onPress={() => openFileOf(props.view, props.file)}
      >
        <View class="size-9 items-center justify-center rounded-lg bg-background/60">
          <Icon name={props.file.kind === "audio" ? "play" : fileIcon(props.file.name)} />
        </View>
        <View class="min-w-0 flex-1">
          <Text class="truncate text-sm font-medium text-foreground group-hover:underline">{props.file.pasted ? "Pasted text" : props.file.name}</Text>
          <Text class="truncate text-xs text-muted-foreground">{about(props.file)}</Text>
        </View>
      </View>
      <Button variant="ghost-muted" size="icon-xs" icon="download" loading={busy()} accessibilityLabel={`Download ${props.file.name}`} hint="Download" onPress={() => void download()} />
    </View>
  );
}

// More files than this are folded, to the first of them.
const MANY = 4;
const FIRST = 3;

export function Files(props: { view: ChatView; prompt: ChatPrompt }) {
  const all = () => props.view.kept(`files:${props.prompt.id}`, false);
  const pictures = () => props.prompt.files.filter((file) => file.kind === "image");
  const videos = () => props.prompt.files.filter((file) => file.kind === "video");
  const others = () => props.prompt.files.filter((file) => file.kind === "audio" || file.kind === "file");
  const shown = () => (all()() || others().length <= MANY ? others() : others().slice(0, FIRST));
  return (
    <View class="items-end gap-1.5">
      <If when={pictures().length > 0}>
        <Pictures view={props.view} files={pictures()} />
      </If>
      <If when={videos().length > 0}>
        <View class="w-80 flex-row flex-wrap justify-end gap-2">
          <Each of={videos()} key={(file) => file.id}>
            {(file) => <Playable name={file().name} class="aspect-[4/3] w-39 rounded-2xl" onPress={() => show(props.view, assetOf(file()))} />}
          </Each>
        </View>
      </If>
      <Each of={shown()} key={(file) => file.id}>
        {(file) => <Card view={props.view} file={file()} />}
      </Each>
      <If when={others().length > MANY}>
        <Button variant="ghost-muted" size="xs" label={all()() ? "Show less" : `Show ${others().length - FIRST} more`} expanded={all()()} onPress={() => (props.view.hold(), all().set(!all()()))} />
      </If>
    </View>
  );
}
