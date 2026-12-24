// What the pages of this area are made of besides the app's controls.
import { cleanup, Clipboard, openUrl, signal, Text, View, type JSX } from "nsh";
import { ScrollArea, toast } from "../../../ui";
import { isWebAddress } from "./words";

/** A settings page: its own scroll place, and a column that stays readable in a wide window. */
export function Page(props: { title: string; description?: string; actions?: JSX.Element; children: JSX.Element; onWidth?: (width: number) => void }) {
  return (
    <ScrollArea contentClass="items-center px-6 pt-6 pb-10">
      <View class="w-full max-w-212 gap-4" onLayout={({ bounds }) => props.onWidth?.(bounds.size.width)}>
        <View class="min-h-8 flex-row flex-wrap items-center gap-x-3 gap-y-2 px-1">
          <View class="min-w-40 flex-1 gap-0.5">
            <Text class="text-base font-semibold text-foreground" role="header">
              {props.title}
            </Text>
            <If when={props.description}><Text class="text-sm text-muted-foreground">{props.description}</Text></If>
          </View>
          {props.actions}
        </View>
        {props.children}
      </View>
    </ScrollArea>
  );
}

/** A heading and its rows inside a larger card. */
export function Section(props: { title: string; description?: string; actions?: JSX.Element; children: JSX.Element }) {
  return (
    <View class="border-t border-border pb-2 first:border-t-0">
      <View class="flex-row flex-wrap items-center gap-x-3 gap-y-2 px-4 pt-4 pb-1">
        <View class="min-w-40 flex-1 gap-0.5">
          <Text class="text-base font-semibold text-foreground" role="header">
            {props.title}
          </Text>
          <If when={props.description}><Text class="text-xs text-muted-foreground">{props.description}</Text></If>
        </View>
        {props.actions}
      </View>
      <View>{props.children}</View>
    </View>
  );
}

/** The time, for "3m ago" and "resets in 2h": it moves twice a minute, and only while the caller lives. */
export function useNow() {
  const now = signal(Date.now());
  const timer = setInterval(() => now.set(Date.now()), 30_000);
  cleanup(() => clearInterval(timer));
  return now;
}

/** Runs a command and says so when it fails. Resolves true when it worked. */
export async function attempt(failure: string, action: () => Promise<unknown>): Promise<boolean> {
  try {
    await action();
    return true;
  } catch (error) {
    toast({ type: "error", title: failure, description: error instanceof Error ? error.message : String(error) });
    return false;
  }
}

/** Opens a page in the browser. The address comes from a server or a vendor's program: only web pages. */
export async function openWebPage(url: string) {
  const opened = isWebAddress(url) && (await openUrl(url).catch(() => ({ opened: false }))).opened;
  if (!opened) toast({ type: "error", title: "Could not open the browser", description: "Copy the link and open it yourself." });
}

/** Copies, and turns its label into "Copied" for a moment. */
export function useCopy() {
  const copied = signal(false);
  let timer: number | null = null;
  cleanup(() => {
    if (timer !== null) clearTimeout(timer);
  });
  return {
    copied,
    copy: (text: string) =>
      void attempt("Could not copy", async () => {
        await Clipboard.writeText(text);
        copied.set(true);
        if (timer !== null) clearTimeout(timer);
        timer = setTimeout(() => copied.set(false), 1500);
      }),
  };
}
