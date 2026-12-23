import "./src/ui/fonts";
import { mount } from "nsh";
import { fixtureClient } from "./src/fixtures";
import { provideClient } from "./src/shell/client";
import { Shell } from "./src/shell/Shell";

// Until the vanish-client binding is in, the app shows invented projects and threads.
provideClient(fixtureClient());

mount(Shell);
