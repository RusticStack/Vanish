// Runs DeviceLive.test.tsx against the real server and an Android emulator that the server starts:
// node scripts/device-live.mjs <vanish program> <Android SDK> <folder of virtual devices> <empty folder> [options of nsh test]
// The folder needs a virtual device called "Vanish Test" with Android 15 and no Google Play. NSH names the nsh
// program. Pictures need the options --target windows --headless.
import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { serve, test, world } from "./live-world.mjs";

const [program, sdk, devices, folder, ...options] = process.argv.slice(2);
if (!program || !sdk || !devices || !folder) throw new Error("device-live.mjs <vanish program> <Android SDK> <folder of virtual devices> <empty folder>");
const here = world(folder);
// Emulators say there that they run.
mkdirSync(here.at("home", "Temp"));

const port = await new Promise((go, fail) => {
  const free = createServer().once("error", fail);
  free.listen(0, "127.0.0.1", () => {
    const { port } = free.address();
    free.close(() => go(String(port)));
  });
});
Object.assign(here.env, { ANDROID_HOME: resolve(sdk), ANDROID_SDK_ROOT: resolve(sdk), ANDROID_AVD_HOME: resolve(devices), ANDROID_ADB_SERVER_PORT: port });
// An adb of its own, which ends with the test: the server would leave one running. It looks for few other emulators.
const adb = spawn(join(sdk, "platform-tools", process.platform === "win32" ? "adb.exe" : "adb"), ["-P", port, "nodaemon", "server"], { env: { ...here.env, ADB_LOCAL_TRANSPORT_MAX_PORT: "5581", ADB_MDNS_OPENSCREEN: "0" }, stdio: "ignore", windowsHide: true });
adb.on("error", (error) => console.error(error.message));

// The pictures of the test go there; NSH makes no folder for them.
mkdirSync(fileURLToPath(new URL("../.nsh/test", import.meta.url)), { recursive: true });
const server = await serve(here, program);
let result = 1;
try {
  await server.project("harbor", here.repository("harbor", { "README.md": "# Harbor\n" }));
  await server.chat("thread-harbor", "harbor", "Look at the harbor", { branch: "main" });
  console.log(`server ${server.url}, process ${server.pid}`);
  result = await test("DeviceLive.test.tsx", { ...server, env: { ...server.env, VANISH_HOME: here.at("app") } }, options);
} finally {
  // An emulator goes on without its server.
  const state = await server.call("device.list", {}).catch(() => ({ devices: [] }));
  for (const { id, kind, state: now } of state.devices) {
    if (kind !== "emulator" || now === "stopped") continue;
    console.log(`${id} is still ${now}: turning it off`);
    await server.call("device.shutdown", { deviceId: id }).catch((error) => console.error(error.message));
  }
  await server.stop();
  adb.kill();
}
process.exit(result);
