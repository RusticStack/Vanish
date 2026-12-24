// A side panel of the desktop as a page: files, a diff, a terminal, a side chat.
import { cleanup, computed, effect } from "nsh";
import { BackHandler } from "nsh/mobile";
import { fileIcon, Icon } from "../../ui";
import { findProject, findThread } from "../client";
import { currentChat } from "../navigation";
import { pageActionsOf, pageBackOf, surfaceKinds, type Surface } from "../panels";
import { SurfaceBody } from "../RightPanel";
import { AboveKeyboard, Page } from "./page";
import { leaveSurface, surfaceOf, surfacePages, type SurfacePage } from "./surfaces";

export function SurfaceView(props: { page: SurfacePage }) {
  // While the page slides away its panel may be gone already.
  let last: Surface | undefined;
  const surface = computed(() => (last = surfaceOf(props.page) ?? last));
  const about = () => {
    const chat = currentChat();
    const thread = chat ? findThread(chat) : undefined;
    return thread ? (findProject(thread.server, thread.projectId)?.title ?? thread.title) : undefined;
  };
  const back = () => pageBackOf(props.page.id)?.() ?? null;
  effect(() => {
    const step = back();
    if (step && surfacePages().at(-1)?.id === props.page.id) cleanup(BackHandler.on("press", () => (step(), true)));
  });
  return (
    <Page title={surface()?.title ?? ""} subtitle={about()} onBack={back() ?? leaveSurface} actions={
        <If
          when={pageActionsOf(props.page.id)}
          else={<Icon name={surface()?.kind === "file" ? fileIcon(surface()!.title) : surfaceKinds[surface()?.kind ?? "files"].icon} size="lg" class="mr-3" />}
        >
          {(actions) => <>{actions()()}</>}
        </If>
      }>
      <AboveKeyboard>
        <If when={surface()}>{(shown) => <SurfaceBody surface={shown()} />}</If>
      </AboveKeyboard>
    </Page>
  );
}
