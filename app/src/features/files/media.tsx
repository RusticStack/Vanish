// Sound and video files, streamed from the server while they play.
import { AudioPlayer, cleanup, signal, Text, untracked, Video, View } from "nsh";
import { Files } from "vanish-native";
import { Button, Icon, Slider } from "../../ui";
import type { Document } from "./documents";
import { Failed, LoadingFile } from "./notices";
import { clockText, fileName } from "./paths";

/** Where the file is loaded from, asked again by `again`: an address does not last. */
function useAddress(document: Document) {
  const url = signal<string | null>(null);
  const failed = signal(false);
  const again = async () => {
    failed.set(false);
    url.set(null);
    try {
      url.set(await Files.url(document.server, document.folder, document.path));
    } catch {
      failed.set(true);
    }
  };
  void again();
  return { url, failed, again: () => void again() };
}

export function VideoView(props: { document: Document }) {
  const { url, failed, again } = useAddress(props.document);
  const name = fileName(props.document.path);
  return (
    <View class="min-h-0 flex-1 items-center justify-center p-4">
      <View class="aspect-video max-h-full w-full max-w-5xl items-center justify-center overflow-hidden rounded-lg">
        <If
          when={!failed()}
          else={
            <View class="size-full items-center justify-center gap-3 border border-border/40 bg-muted/40 p-4" role="alert">
              <View class="flex-row items-center gap-1.5">
                <Icon name="triangle-alert" size="sm" tone="muted" />
                <Text class="text-sm text-muted-foreground">{`Video unavailable · ${name}`}</Text>
              </View>
              <Button variant="secondary" size="sm" icon="rotate-cw" label="Retry video" onPress={again} />
            </View>
          }
        >
          <If when={url()} else={<View class="size-full bg-muted/60" role="status" accessibilityLabel="Loading video" />}>
            {(src) => <Video src={src()} class="size-full bg-black" accessibilityLabel={name} controls paused onError={() => failed.set(true)} />}
          </If>
        </If>
      </View>
    </View>
  );
}

export function AudioView(props: { document: Document }) {
  const { url, failed, again } = useAddress(props.document);
  return (
    <If when={!failed()} else={<Failed message="Unable to load audio." onRetry={again} />}>
      <If when={url()} else={<LoadingFile />}>
        {(src) => {
          // A source it refuses throws; one that does not load is told later.
          try {
            return <Player player={new AudioPlayer(untracked(src))} name={fileName(props.document.path)} onError={() => failed.set(true)} />;
          } catch {
            queueMicrotask(() => failed.set(true));
            return <LoadingFile />;
          }
        }}
      </If>
    </If>
  );
}

function Player(props: { player: AudioPlayer; name: string; onError: () => void }) {
  const player = untracked(() => props.player);
  const length = signal(0);
  const at = signal(0);
  const playing = signal(false);
  const muted = signal(false);
  player.on("load", (load) => length.set(Number.isFinite(load.duration) ? load.duration : 0));
  player.on("progress", (progress) => at.set(progress.currentTime));
  player.on("end", () => playing.set(false));
  player.on("error", () => props.onError());
  player.preload();
  cleanup(() => player.dispose());
  const toggle = () => {
    const on = !untracked(playing);
    playing.set(on);
    // What went wrong comes as `error`.
    if (on) player.play().catch(() => playing.set(false));
    else player.pause();
  };
  const mute = () => {
    muted.set(!untracked(muted));
    player.volume = untracked(muted) ? 0 : 1;
  };
  const seek = (seconds: number) => {
    at.set(seconds);
    player.seek(seconds);
  };
  return (
    <View class="min-h-0 flex-1 items-center justify-center p-6">
      <View class="w-full max-w-xl flex-row items-center gap-3 rounded-xl border border-border bg-card px-3 py-2" role="group" accessibilityLabel={props.name}>
        <Button
          variant="ghost"
          size="icon-sm"
          icon={playing() ? "pause" : "play"}
          accessibilityLabel={`${playing() ? "Pause" : "Play"} ${props.name}`}
          hint={playing() ? "Pause" : "Play"}
          onPress={toggle}
        />
        <Text class="text-xs text-muted-foreground tabular-nums">{`${clockText(at())} / ${clockText(length())}`}</Text>
        <Slider class="min-w-0 flex-1" accessibilityLabel="Position" value={at()} max={Math.max(length(), 1)} step={1} disabled={length() === 0} onChange={seek} />
        <Button variant="ghost" size="icon-sm" icon={muted() ? "volume-x" : "volume-2"} accessibilityLabel="Mute" hint={muted() ? "Unmute" : "Mute"} selected={muted()} onPress={mute} />
      </View>
    </View>
  );
}
