import "./src/shell/start";
import "./src/ui/fonts";
import { mount } from "nsh";
import { Live } from "vanish-native";
import { provideClient } from "./src/shell/client";
import { nativeClient } from "./src/shell/native-client";
import { Shell } from "./src/shell/Shell";

if (Live.fixtures()) {
  const { fixtureClient } = await import("./src/fixtures");
  provideClient(fixtureClient());
} else {
  provideClient(nativeClient());
}

mount(Shell);
