// Imported before the shell: parts of it read the client while they load.
import { signal } from "nsh";
import { fixtureClient } from "../../../fixtures";
import { provideClient } from "../../../shell/client";

const client = fixtureClient();
export const hasProjects = signal(true);
provideClient({ ...client, projects: () => (hasProjects() ? client.projects() : []) });
