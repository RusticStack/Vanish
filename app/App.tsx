import "./src/shell/start";
import "./src/ui/fonts";
import { mount } from "nsh";
import { Live } from "vanish-native";
import { provideClient } from "./src/shell/client";
import { nativeClient } from "./src/shell/native-client";

if (Live.fixtures()) {
  const { fixtureClient } = await import("./src/fixtures");
  provideClient(fixtureClient());
} else {
  provideClient(nativeClient());
}

// After the client: the areas read it as they load.
const { Shell } = await import("./src/shell/Shell");
mount(Shell);
