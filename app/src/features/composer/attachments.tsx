// What travels with the message: files, pictures, comments on code and terminal excerpts.
import { Image, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { Button, cx, focusRing, Icon, type IconName, phone, Popover, Progress, ScrollArea, tooltip } from "../../ui";
import type { DraftContext } from "../../shell/api";
import type { Attachment } from "./data";
import { sizeText } from "./logic";

function Tile(props: { attachment: Attachment; onOpen: () => void; onRemove: () => void; onRetry: () => void }) {
  const file = () => props.attachment;
  const failed = () => file().state === "failed";
  const note = () =>
    failed()
      ? (file().problem ?? "Upload failed")
      : file().state === "preparing"
        ? "Preparing"
        : file().state === "uploading"
          ? `${file().progress ?? 0}%`
          : sizeText(file().sizeBytes);
  return (
    <View
      class={cx("h-12 max-w-56 flex-row items-center gap-2 rounded-lg border bg-background pr-1", failed() ? "border-destructive/64" : "border-border")}
      accessible={false}
      role="group"
      accessibilityLabel={`${file().name}, ${note()}`}
    >
      <If
        when={file().preview}
        else={
          <If when={file().text} else={<View class="pl-2.5"><Icon name={file().kind === "image" ? "image" : "file-text"} /></View>}>
            <Press class={cx("size-11.5 items-center justify-center rounded-l-lg", focusRing)} accessibilityLabel={`Read ${file().name}`} tooltip={tooltip("Read the text")} onPress={props.onOpen}>
              <Icon name="file-text" />
            </Press>
          </If>
        }
      >
        {(preview) => (
          <Press class={cx("size-11.5 items-center justify-center overflow-hidden rounded-l-lg", focusRing)} accessibilityLabel={`${file().kind === "image" ? "Preview" : "Play"} ${file().name}`} onPress={props.onOpen}>
            <If when={file().kind === "image"} else={<Icon name="play" />}>
              <Image src={preview()} class="size-11.5" />
            </If>
          </Press>
        )}
      </If>
      <View class="min-w-0 shrink">
        <Text class="truncate text-xs font-medium text-foreground">{file().name}</Text>
        <Text class={cx("truncate text-xs", failed() ? "text-destructive-foreground" : "text-muted-foreground")}>{note()}</Text>
        <If when={file().state === "uploading"}><Progress accessibilityLabel={`Uploading ${file().name}`} value={file().progress ?? 0} class="h-0.5" /></If>
      </View>
      <If when={failed()}><Button variant="ghost-muted" size="icon-xs" icon="refresh-cw" accessibilityLabel={`Retry ${file().name}`} hint="Try again" onPress={props.onRetry} /></If>
      <Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel={`Remove ${file().name}`} hint="Remove" onPress={props.onRemove} />
    </View>
  );
}

const contextIcons: Record<DraftContext["kind"], IconName> = { "review-comment": "message-square-text", terminal: "square-terminal", mention: "file", "preview-annotation": "globe", response: "reply" };

function ContextDetails(props: { context: DraftContext }) {
  const context = props.context;
  if (context.kind === "mention") return <Text class="text-xs text-popover-foreground">{context.path}</Text>;
  if (context.kind === "response") return <Text class="line-clamp-6 text-sm text-popover-foreground">{context.citation.text}</Text>;
  if (context.kind === "preview-annotation")
    return (
      <View class="gap-2">
        <Text class="text-xs font-medium text-popover-foreground">{context.pageTitle ?? context.pageUrl}</Text>
        <Text class="text-xs text-muted-foreground">{[context.pageTitle && context.pageUrl, context.targetSummary].filter(Boolean).join(" · ")}</Text>
        <If when={context.comment}>{(comment) => <Text class="text-sm text-popover-foreground">{comment()}</Text>}</If>
      </View>
    );
  const comment = context.kind === "review-comment";
  return (
    <View class="gap-2">
      <Text class="text-xs font-medium text-popover-foreground">{comment ? context.filePath : context.terminalLabel}</Text>
      <Text class="text-xs text-muted-foreground">{comment ? `${context.sectionTitle} · ${context.rangeLabel}` : `Lines ${context.lineStart} to ${context.lineEnd}`}</Text>
      <If when={comment && context.text}><Text class="text-sm text-popover-foreground">{context.text}</Text></If>
      <View class="max-h-64 rounded-lg border border-border bg-code">
        <ScrollArea class="shrink" contentClass="p-2">
          <View selectable>
            <Text class="font-mono text-xs text-foreground">{comment ? context.diff : context.text}</Text>
          </View>
        </ScrollArea>
      </View>
    </View>
  );
}

function ContextChip(props: { context: DraftContext; onRemove: () => void }) {
  return (
    <View class="h-7 max-w-64 flex-row items-center rounded-lg border border-border bg-background pr-0.5">
      <View class="min-w-0 shrink">
        <Popover
          placement="top"
          align="start"
          width="lg"
          padding="compact"
          trigger={
            <Press class={cx("h-6 min-w-0 shrink flex-row items-center gap-1.5 rounded-md pl-2 pr-1", phone("h-12"), focusRing)} accessibilityLabel={props.context.label} tooltip={tooltip(props.context.label)}>
              <Icon name={contextIcons[props.context.kind]} size="sm" tone="info" />
              <Text class="min-w-0 shrink truncate text-xs font-medium text-foreground">{props.context.label}</Text>
            </Press>
          }
        >
          <ContextDetails context={props.context} />
        </Popover>
      </View>
      <Button variant="ghost-muted" size="icon-micro" icon="x" accessibilityLabel={`Remove ${props.context.label}`} hint="Remove" onPress={props.onRemove} />
    </View>
  );
}

export function AttachmentStrip(props: {
  attachments: readonly Attachment[];
  contexts: readonly DraftContext[];
  onOpen: (id: string) => void;
  onRemove: (id: string) => void;
  onRetry: (id: string) => void;
  onRemoveContext: (id: string) => void;
}) {
  return (
    <If when={props.attachments.length + props.contexts.length > 0}>
      <View style={{ maxHeight: 128 }}>
        <ScrollArea class="shrink" contentClass="flex-row flex-wrap items-center gap-2 px-3 pt-3">
          <Each of={props.attachments} key={(attachment) => attachment.id}>
            {(attachment) => <Tile attachment={attachment()} onOpen={() => props.onOpen(attachment().id)} onRemove={() => props.onRemove(attachment().id)} onRetry={() => props.onRetry(attachment().id)} />}
          </Each>
          <Each of={props.contexts} key={(context) => context.id}>
            {(context) => <ContextChip context={context()} onRemove={() => props.onRemoveContext(context().id)} />}
          </Each>
        </ScrollArea>
      </View>
    </If>
  );
}
