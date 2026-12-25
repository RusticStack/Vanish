# vanish-device

Android emulators and phones of the server's computer, seen and used from the app and by agents. Runs without Node.

`vanish-device-wire` has what the app needs too: the messages of a screen's stream.

## What it covers

- **SDK** (`sdk`): the user's own, from `ANDROID_HOME`, `ANDROID_SDK_ROOT`, the usual folders and `PATH`. Nothing is downloaded; what is missing is named.
- **Devices** (`service`, `avd`, `adb`): virtual devices from their files, running ones and phones as adb reports them, also those that did not allow the computer yet. adb is spoken to over its own socket and tells changes by itself. Its server is started when there is none and never ended: other programs use it.
- **Emulators** (`emulator`): started without a window, turned off, and watched until Android is up. One that does not start says why, from its own log.
- **Screens** (`screen`): JPEG pictures over a WebSocket, only while somebody looks and something changes, each one acknowledged. A picture a slow viewer did not take is replaced by the next one.
- **Input**: fingers, wheel, keys, text, the buttons of a phone.
- **Settings** (`settings`, `act`): dark mode, text size, reduced motion, network, turning, location, permissions, links, starting and ending apps.
- **Elements** (`elements`): what is on the screen as text, from `uiautomator`, up to a limit.
- **Tools** (`tools`): `Devices::tool` answers the `device_*` tools of agents. Their positions count in the picture agents see, which can be smaller than the screen.

While devices are switched off nothing is looked for and no program is started. While nobody looks at a list, adb is not followed.

## Where the pictures come from

Measured on Windows 11 with the PC fully loaded, December 2026, emulator 37.2.13 with Android 15 (1080 x 2400), pictures of 540 x 1200:

| | emulator's gRPC, raw | scrcpy 5.2, H.264 |
| --- | --- | --- |
| Pictures in a second while scrolling | 24 to 38 | 10 to 17 |
| CPU of the emulator while dragging, in % of a core | 58 to 63 | 112 to 157 |
| Finger to picture, median and 90th percentile | 81 to 99, 106 to 115 ms | 92 to 99, 134 to 231 ms |
| First picture | 0.6 s | 0.7 to 1.1 s |
| Work of the server for a picture | 6 ms | 10 ms |
| When nothing moves | nothing | nothing, or a repeated picture of 1 kB |

So emulators we started (or that offer gRPC with its token) are shown through `streamScreenshot`; phones and all other emulators through scrcpy's server, which decodes in Rust with `rusty_h264-decoder`. PNG pictures by gRPC cost 70 % of a core more, `screencap` takes 0.5 to 1 s, `screenrecord` ends after three minutes and takes no input.

The messages of the emulator's gRPC are the few that are used, by hand from the `emulator_controller.proto` of the SDK, over `h2`: `tonic` with a generated client would bring a second HTTP server. scrcpy's server (`src/scrcpy`, Apache-2.0) is the published file, unchanged; a test checks its hash. To update: take `scrcpy-server-v<version>` of the release, change the version and the hash here and in `app/scripts/licenses.mjs`, compare `src/scrcpy/input.rs` with its control messages, and try it on a phone.

## Traps

- An emulator has gRPC only when it was started with `-grpc`, and its token only in the file it writes for itself.
- Emulators start without their saved state (`-no-snapshot-load`, 40 s instead of 10): of five starts from one, two had no working sensors, so the screen did not turn, and one drew nothing but black. It is still saved at the end, because Android Studio would otherwise go back to an older one.
- Events of `streamInputEvent` arrive but texts and wheels do nothing, so a wheel is a finger that drags. A list only starts to scroll with the finger's first movement and moves with the next one, so one step of a wheel is a way of several.
- Android forgets what an emulator's keyboard sends at once beyond about eight letters: of 43 letters none arrived, in bursts of six every second time not all. Over scrcpy a busy device mixes the letters up. So longer text is pasted, which also takes the device's clipboard. `input text` took 11 s for 200 letters.
- The first text field on a new emulator can bring up an introduction to the stylus. It takes the keys, and `uiautomator` does not list it.
- An emulator turns its pictures as it is held, not as Android has turned the screen: an app that is always wide, or a locked rotation, lies on its side in them. So Android is asked (`emulator/turns.rs`) and the picture turned here.
- Both sources send a picture whenever an app draws, also the same again: those are not passed on.
- Whoever waits for a device to change uses `followed`: a plain receiver waits for ever when nobody looks at a list.

## Tests

`cargo test -p vanish-device` needs no SDK: `tests/fake` is an adb server, an emulator with gRPC and a phone with scrcpy, as programs of their own. No test speaks to the adb server of the computer.

`tests/live` does the same on a real emulator or phone and prints what it measured. It uses Android's settings app and sets back what it changes:

```
VANISH_TEST_DEVICE=<its id> cargo test -p vanish-device --test devices
```

## Missing

- iOS, devices of another computer over SSH, recording a video, sound: left out on purpose.
- Several fingers of agents, and pinching with the mouse.
- Files dropped on a screen.
