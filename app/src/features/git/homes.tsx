import { cleanup, computed, List, signal, Text, untracked, View } from "nsh";
import { GitRemotes, type GitMirrorReport, type GitMirrorRow, type GitPlace, type GitRemoteInfo, type GitRemoteState } from "vanish-native";
import { attempt, confirm, liveValue, prompt, type ChatRef } from "../../shell/api";
import { Button, cx, Dialog, Field, onPhone, PanelRow, ScrollArea, Select, Spinner, toast, useOwnWindow, windowOf } from "../../ui";
import { follow, placeFor } from "./data";

export const remotesTitle = "Git remotes and large files";
const showing = signal<GitPlace | null>(null);
const where = windowOf(showing);

export const openRemotes = (place: GitPlace) => showing.set(place);
export function openGitHomes(chat: ChatRef | null, server: string, projectId: string | null) {
  openRemotes(untracked(() => placeFor({ chat, server, projectId })));
}

export function RemotesHost() {
  const own = useOwnWindow();
  return (
    <Each of={own(where()) && showing() ? [showing()!] : []} key={(place) => place}>
      {(place) => <RemotesDialog place={place()} />}
    </Each>
  );
}

/** A plain checkout keeps the single Git action. Its menu can still open the dialog. */
export function RemoteSummary(props: { place: GitPlace }) {
  const state = follow(() => props.place, (place) => new GitRemotes(place));
  const info = () => state().info;
  return (
    <If when={info()?.show || state().error}>
      <View>
        <PanelRow testID="git-remote-summary" icon="cloud-cog" label="Remotes" accessibilityLabel={remotesTitle} onPress={() => openRemotes(props.place)} />
        <View class="gap-0.5 px-2 pb-1">
          <If when={info()?.primary}>{(name) => <Text class="truncate text-xs text-muted-foreground">{`Primary · ${name()}`}</Text>}</If>
          <If when={info()?.mirror}>{(name) => <Text class="truncate text-xs text-muted-foreground">{`Mirror · ${name()}`}</Text>}</If>
          <If when={info()?.report}>
            {(report) => <Text class={cx("text-xs", report().warning ? "text-warning-foreground" : "text-muted-foreground")}>{report().title}</Text>}
          </If>
          <If when={state().error ?? info()?.warning}>{(why) => <Text class="text-xs text-warning-foreground">{why()}</Text>}</If>
          <If when={info()?.missing ?? info()?.largeFilesError}>{(message) => <Text class="text-xs text-warning-foreground">{message()}</Text>}</If>
        </View>
      </View>
    </If>
  );
}

interface Details {
  source: GitRemotes;
  state: GitRemoteState;
  info: GitRemoteInfo;
}

function Choices(props: Details) {
  const draft = signal<{ primary: string; mirror: string } | null>(null);
  const primary = () => draft()?.primary ?? props.info.chosenPrimary ?? "";
  const mirror = () => draft()?.mirror ?? props.info.chosenMirror ?? "";
  const mirrors = () => [{ label: "No mirror", value: "" }, ...props.info.options.filter((item) => item.value !== primary())];
  const save = async (reset: boolean) => {
    const revision = props.state.revision;
    const first = reset ? "" : primary();
    const second = reset ? "" : mirror();
    if (await attempt("Could not save Git remotes", props.source.save(revision, first, second))) draft.set(null);
  };
  return (
    <View class="gap-2">
      <View class={onPhone() ? "gap-3" : "flex-row gap-3"}>
        <View class={onPhone() ? "" : "min-w-0 flex-1"}>
          <Field label="Primary">
            <Select
              accessibilityLabel="Primary"
              options={props.info.options}
              placeholder={props.info.primary ?? "Choose a remote"}
              value={primary() || null}
              disabled={props.state.busy || !props.info.options.length}
              onChange={(value) => draft.set({ primary: value, mirror: value === mirror() ? "" : mirror() })}
            />
          </Field>
        </View>
        <View class={onPhone() ? "" : "min-w-0 flex-1"}>
          <Field label="Mirror">
            <Select
              accessibilityLabel="Mirror"
              options={mirrors()}
              placeholder={props.info.mirror ?? "No mirror"}
              value={mirror()}
              disabled={props.state.busy || !primary()}
              onChange={(value) => draft.set({ primary: primary(), mirror: value })}
            />
          </Field>
        </View>
      </View>
      <If when={!props.info.chosenPrimary && !draft()}>
        <Text class="text-sm text-muted-foreground">{props.info.options.length ? "Using Git defaults. Choose a primary before adding a mirror." : "This checkout has no Git remotes."}</Text>
      </If>
      <If when={props.info.warning}>{(why) => <Text class="text-sm text-warning-foreground">{why()}</Text>}</If>
      <If when={draft() || props.info.chosenPrimary || props.info.chosenMirror}>
        <View class="flex-row flex-wrap items-center justify-end gap-2">
          <If when={props.info.chosenPrimary || props.info.chosenMirror}>
            <Button label="Reset to Git defaults" size="sm" variant="ghost" disabled={props.state.busy} onPress={() => save(true)} />
          </If>
          <If when={draft()}>
            <Button label="Cancel" size="sm" variant="outline" disabled={props.state.busy} onPress={() => draft.set(null)} />
            <Button label="Save remotes" size="sm" disabled={props.state.busy} onPress={() => save(false)} />
          </If>
        </View>
      </If>
    </View>
  );
}

const rowHeight = onPhone() ? 60 : 48;

function Comparison(props: Details & { report: GitMirrorReport }) {
  const report = () => props.report;
  const count = computed(() => report().branches);
  const rows = computed(() => Array.from({ length: count() }, (_, index) => index));
  let closed = false;
  cleanup(() => (closed = true));
  const keep = async (index: number, row: GitMirrorRow) => {
    const revision = props.state.revision;
    const local = await prompt({
      title: `Keep ${row.name} locally?`,
      description: `Fetch commit ${row.commit} from ${props.info.mirror} into a new local branch. Your current branch stays checked out.`,
      label: "Local branch name",
      value: `mirror/${row.name}`,
      confirmLabel: "Create local branch",
    });
    if (closed || !local) return;
    if (await attempt("Could not keep the mirror commit", props.source.rescue(revision, index, local))) {
      toast({ type: "success", title: `Created local branch ${local}` });
    }
  };
  return (
    <View class="gap-2 border-t border-border pt-3">
      <Text class={cx("text-sm font-medium", report().warning ? "text-warning-foreground" : "text-foreground")}>{report().title}</Text>
      <If when={report().detail}>{(detail) => <Text class="text-sm text-muted-foreground">{detail()}</Text>}</If>
      <If when={report().lastError}>
        {(error) => <Text class="text-sm text-warning-foreground">{`Last mirror error · ${error()}`}</Text>}
      </If>
      <If when={count() > 0}>
        <List
          each={rows()}
          keyExtractor={(index) => String(index)}
          estimatedItemSize={rowHeight}
          style={{ height: Math.min(3, count()) * rowHeight }}
          accessibilityLabel="Mirror branches"
          keyboardShouldPersistTaps="handled"
        >
          {(index) => (
            <If when={report().branches > index() ? props.source.branch(index()) : null}>
              {(row) => (
                <View class="flex-row items-center gap-2" style={{ height: rowHeight }}>
                  <View class="min-w-0 flex-1">
                    <Text class="truncate font-mono text-sm text-foreground">{row().name}</Text>
                    <Text class="truncate text-xs text-muted-foreground">{row().label}</Text>
                  </View>
                  <If when={row().commit}>
                    <Button variant="outline" size="sm" label="Keep locally" accessibilityLabel={`Keep ${row().name} locally`} disabled={props.state.busy} onPress={() => keep(index(), row())} />
                  </If>
                </View>
              )}
            </If>
          )}
        </List>
      </If>
    </View>
  );
}

function LargeFiles(props: Details) {
  let closed = false;
  cleanup(() => (closed = true));
  const download = async () => {
    const revision = props.state.revision;
    const review = props.info.askDownload;
    if (review && !(await confirm({
      title: "Download from another host?",
      description: `Git LFS will request the missing files from ${props.info.download}. Allow this address for this download only?`,
      confirmLabel: "Download once",
    }))) return;
    if (!closed) await attempt("Could not download large files", props.source.download(revision, review));
  };
  return (
    <View class="gap-2 border-t border-border pt-3">
      <Text class="text-sm font-medium text-foreground">Large files</Text>
      <If when={props.info.largeFilesError} else={<Text class="text-sm text-muted-foreground">{props.info.missing ?? "No large files missing"}</Text>}>
        {(why) => <Text class="text-sm text-warning-foreground">{why()}</Text>}
      </If>
      <If when={props.info.download}>{(address) => <Text class="text-xs text-muted-foreground">{`Download · ${address()}`}</Text>}</If>
      <If when={props.info.upload}>{(address) => <Text class="text-xs text-muted-foreground">{`Upload · ${address()}`}</Text>}</If>
      <If when={props.info.blocked}>{(why) => <Text class="text-sm text-warning-foreground">{why()}</Text>}</If>
      <If when={props.info.missing}>
        <Button class="self-start" variant="outline" icon="cloud-download" label="Download large files" disabled={props.state.busy || !!props.info.blocked} onPress={download} />
      </If>
    </View>
  );
}

function RemotesDialog(props: { place: GitPlace }) {
  const source = new GitRemotes(untracked(() => props.place));
  const state = liveValue(source);
  cleanup(() => source.dispose());
  const close = () => showing.set(null);
  return (
    <Dialog
      open
      size="xl"
      title={remotesTitle}
      description={state().folder}
      onOpenChange={(open) => !open && close()}
      testID="git-remotes"
      footer={
        <>
          <Button variant="outline" icon="refresh-cw" label="Refresh" loading={state().busy} onPress={() => source.refresh()} />
          <Button label="Done" onPress={close} />
        </>
      }
    >
      <ScrollArea class="max-h-128 shrink" contentClass="gap-4">
        <If when={state().error}>{(why) => <Text class="text-sm text-destructive-foreground">{why()}</Text>}</If>
        <If when={state().busy && !state().info}><Spinner /></If>
        <If when={state().info}>
          {(info) => (
            <>
              <Choices source={source} state={state()} info={info()} />
              <If when={info().report}>
                {(report) => <Comparison source={source} state={state()} info={info()} report={report()} />}
              </If>
              <If when={info().readyToCompare}>
                <Text class="text-sm text-muted-foreground">Refresh to compare these remotes.</Text>
              </If>
              <LargeFiles source={source} state={state()} info={info()} />
            </>
          )}
        </If>
      </ScrollArea>
    </Dialog>
  );
}
