// The app while the server on this computer cannot be started.
import { mount } from "nsh";
import { provideClient } from "../shell/client";
import { fixtureClient } from ".";

provideClient(fixtureClient({ serverError: "Another program uses the data folder C:/Users/me/.vanish." }));
const { Shell } = await import("../shell/Shell");
mount(Shell);
