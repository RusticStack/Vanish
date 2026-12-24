// The app while a newer version is there. Links lead the invented update on:
// `vanish://update/half`, `/downloaded`, `/idle` and `/refused`.
import { mount, UrlScheme } from "nsh";
import { provideClient } from "../shell/client";
import { pretendUpdates } from "../shell/updates";
import { fixtureClient } from ".";

const notes = "## New\n- Chats of other computers open twice as fast\n- The terminal finds text in what scrolled away\n\n## Fixed\n- A long branch name no longer hides the pull request";

let report: (percent: number | undefined) => void = () => {};
let downloaded = () => {};
let refused: (error: Error) => void = () => {};
let ended: (gone: boolean) => void = () => {};

pretendUpdates({
  installed: () => "1.0.0",
  look: async () => ({ version: "1.1.0", notes, installs: true }),
  download: (progress, cancel) =>
    new Promise((resolve, reject) => {
      report = progress;
      downloaded = resolve;
      refused = reject;
      cancel.addEventListener("abort", () => reject(Object.assign(new Error("cancelled"), { name: "AbortError" })));
    }),
  makeWay: () => new Promise((resolve) => (ended = resolve)),
  goOn: () => ended(false),
  install: () => new Promise(() => {}),
});
provideClient(fixtureClient());
const { Shell } = await import("../shell/Shell");
mount(Shell);

UrlScheme.on("open", ({ url }) => {
  if (url === "vanish://update/half") report(50);
  if (url === "vanish://update/downloaded") downloaded();
  if (url === "vanish://update/idle") ended(true);
  if (url === "vanish://update/refused") refused(new Error("The connection dropped before this finished."));
});
