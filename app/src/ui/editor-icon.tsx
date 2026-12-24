import { Image, type ImageAsset } from "nsh";
import antigravity from "./brands/antigravity.png";
import cursor from "./brands/editors/cursor.svg";
import trae from "./brands/editors/trae.svg";
import kiro from "./brands/editors/kiro.svg";
import vscode from "./brands/editors/vscode.svg";
import vscodeInsiders from "./brands/editors/vscode-insiders.svg";
import vscodium from "./brands/editors/vscodium.svg";
import zed from "./brands/editors/zed.svg";
import devin from "./brands/editors/devin.svg";
import idea from "./brands/editors/idea.svg";
import aqua from "./brands/editors/aqua.svg";
import clion from "./brands/editors/clion.svg";
import datagrip from "./brands/editors/datagrip.svg";
import dataspell from "./brands/editors/dataspell.svg";
import goland from "./brands/editors/goland.svg";
import phpstorm from "./brands/editors/phpstorm.svg";
import pycharm from "./brands/editors/pycharm.svg";
import rider from "./brands/editors/rider.svg";
import rubymine from "./brands/editors/rubymine.svg";
import rustrover from "./brands/editors/rustrover.svg";
import webstorm from "./brands/editors/webstorm.svg";
import fileManager from "./brands/editors/file-manager.svg";
import { cx } from "./cx";
import { Icon } from "./icon";

const marks: Record<string, ImageAsset> = {
  antigravity,
  cursor,
  trae,
  kiro,
  vscode,
  "vscode-insiders": vscodeInsiders,
  vscodium,
  zed,
  devin,
  idea,
  aqua,
  clion,
  datagrip,
  dataspell,
  goland,
  phpstorm,
  pycharm,
  rider,
  rubymine,
  rustrover,
  webstorm,
  "file-manager": fileManager,
};
/** One color, which is the text's. */
const plain = new Set(["cursor", "trae", "zed", "devin"]);

/** The mark of an editor, by its id on the server. */
export function EditorIcon(props: { editor: string | null | undefined; class?: string }) {
  const mark = () => marks[props.editor ?? ""];
  return (
    <If when={mark()} else={<Icon name="square-arrow-out-up-right" size="sm" class={props.class} />}>
      {(src) => <Image src={src()} class={cx("size-3.5 shrink-0", plain.has(props.editor ?? "") && "tint-foreground", props.class)} accessibilityElementsHidden />}
    </If>
  );
}
