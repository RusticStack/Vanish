// The app with a second computer that has none of the projects.
import { mount } from "nsh";
import { provideClient } from "../shell/client";
import { fixtureClient } from ".";

provideClient(fixtureClient({ servers: [{ server: "workshop", label: "Workshop", connected: true, text: "Connected", canUpdate: false }] }));
const { Shell } = await import("../shell/Shell");
mount(Shell);
