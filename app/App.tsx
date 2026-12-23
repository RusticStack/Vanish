import "./src/ui/fonts";
import { mount } from "nsh";
import { fixtureClient } from "./src/fixtures";
import { fixturePanel } from "./src/fixtures/panel";
import { fixtureSidebar } from "./src/fixtures/sidebar";
import { provideSidebarData } from "./src/features/sidebar/data";
import { providePanelData } from "./src/features/thread-panel/data";
import { provideClient } from "./src/shell/client";
import { Shell } from "./src/shell/Shell";

// Until the vanish-client binding is in, the app shows invented projects and threads.
provideClient(fixtureClient());
provideSidebarData(fixtureSidebar());
providePanelData(fixturePanel());

mount(Shell);
