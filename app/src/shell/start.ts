// Imported before every other module of the app, so that they may use `client()` as they load.
// Rust reads the threads of the last run meanwhile.
import { Live } from "vanish-native";
import { provideClient } from "./client";

if (Live.fixtures()) {
  const { fixtureClient } = await import("../fixtures");
  provideClient(fixtureClient());
} else {
  Live.start();
  const { nativeClient } = await import("./native-client");
  provideClient(nativeClient());
}
