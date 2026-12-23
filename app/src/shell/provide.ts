// Imported before the shell: parts of it read the client while they load.
import { Live } from "vanish-native";
import { provideClient } from "./client";
import { nativeClient } from "./native-client";

if (Live.fixtures()) {
  const { fixtureClient } = await import("../fixtures");
  provideClient(fixtureClient());
} else {
  provideClient(nativeClient());
}
