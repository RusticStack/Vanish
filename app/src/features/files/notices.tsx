// What stands in the place of a file, or above it.
import { Text, View, type JSX } from "nsh";
import { Button, cx, Spinner } from "../../ui";

/** One line over the whole width: something about the file that is not in it. */
export function Strip(props: { text: string; tone?: "muted" | "warning"; children?: JSX.Element }) {
  return (
    <View
      class={cx("flex-row flex-wrap items-center gap-2 border-b px-3 py-1.5", props.tone === "warning" ? "border-warning/20 bg-warning/8" : "border-border")}
      role="status"
      accessibilityLiveRegion="polite"
    >
      <Text class={cx("min-w-0 shrink text-xs", props.tone === "warning" ? "text-warning-foreground" : "text-muted-foreground")}>{props.text}</Text>
      {props.children}
    </View>
  );
}

export function LoadingFile() {
  return (
    <View class="flex-1 items-center justify-center">
      <Spinner size="lg" tone="muted" label="Loading file" />
    </View>
  );
}

/** A file that could not be read. */
export function ReadFailure(props: { message: string; path: string; hint?: string; onRetry: () => void }) {
  return (
    <View class="flex-1 items-center justify-center gap-3 px-6 py-6" role="alert">
      <Text class="text-center text-xs text-destructive-foreground">{props.message}</Text>
      <View class="items-center gap-0.5">
        <Text class="text-xs text-muted-foreground">Attempted path</Text>
        <View selectable>
          <Text class="text-center font-mono text-xs text-foreground">{props.path}</Text>
        </View>
      </View>
      <If when={props.hint}>{(hint) => <Text class="text-center text-xs text-muted-foreground">{hint()}</Text>}</If>
      <Button variant="outline" size="xs" label="Try again" onPress={() => props.onRetry()} />
    </View>
  );
}

/** What went wrong inside a file, with a way to try once more where that can help. */
export function Failed(props: { message: string; onRetry?: () => void }) {
  return (
    <View class="flex-1 items-center justify-center gap-3 px-6" role="alert">
      <Text class="text-center text-xs text-destructive-foreground">{props.message}</Text>
      <If when={props.onRetry}>{(retry) => <Button variant="outline" size="xs" label="Try again" onPress={() => retry()()} />}</If>
    </View>
  );
}

/** A file this app has no view for. */
export function NoPreview(props: { title: string; text: string; children?: JSX.Element }) {
  return (
    <View class="flex-1 items-center justify-center gap-3 px-6">
      <View class="items-center gap-1">
        <Text class="text-sm font-medium text-foreground">{props.title}</Text>
        <Text class="text-center text-xs text-muted-foreground">{props.text}</Text>
      </View>
      <View class="flex-row flex-wrap justify-center gap-2">{props.children}</View>
    </View>
  );
}
