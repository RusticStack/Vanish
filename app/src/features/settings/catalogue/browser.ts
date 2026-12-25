// The browser that runs on the servers.
import { onPhone } from "../../../ui";
import { page } from "./types";

const zooms = [0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3];

export const browser = page("browser", [
  {
    title: "Agent access",
    entries: [
      {
        id: "agent-browser-access",
        title: "Agent browser access",
        description: "Allow agents to use the shared browser. Projects can override it.",
        terms: "preview tools automation mcp web",
        kind: "switch",
        server: "enableAgentBrowserAccess",
      },
    ],
  },
  {
    title: "Browsing",
    entries: [
      {
        id: "browser-profiles",
        title: "Browser profiles",
        description: "Profiles separate cookies and logins. Incognito data is cleared when its last tab closes.",
        terms: "cookies cache login session private incognito clear data",
        kind: "custom",
      },
      {
        id: "browser-link-target",
        title: "Open links in",
        description: onPhone() ? "Where links in the chat and terminal open." : "Where links in the chat and terminal open. Hold Ctrl while clicking a link in a chat, or Ctrl + Shift in a terminal, to open it in your default browser either way.",
        terms: "url system default external",
        kind: "choice",
        device: "browserLinkTarget",
        choices: [
          { value: "system", label: "Your default browser" },
          { value: "app", label: "Vanish" },
        ],
      },
      {
        id: "browser-auto-show-floating-preview",
        title: "Auto-show floating preview",
        description: "Show the floating preview when an agent opens a browser, unless the agent says otherwise, and when you close the right panel.",
        terms: "mini player picture popup",
        kind: "switch",
        device: "browserAutoShowFloatingPreview",
      },
      {
        id: "browser-search-engine",
        title: "Search engine",
        description: "What the address bar searches when you type something that isn't a URL.",
        terms: "duckduckgo google bing brave kagi ecosia",
        kind: "choice",
        device: "browserSearchEngine",
        choices: [
          { value: "duckduckgo", label: "DuckDuckGo" },
          { value: "google", label: "Google" },
          { value: "bing", label: "Bing" },
          { value: "brave", label: "Brave Search" },
          { value: "kagi", label: "Kagi" },
          { value: "ecosia", label: "Ecosia" },
          { value: "custom", label: "Custom" },
        ],
      },
      {
        id: "browser-custom-search-url",
        title: "Custom search URL",
        description: "Use %s where the search terms go.",
        terms: "search engine template",
        kind: "custom",
        device: "browserCustomSearchUrl",
      },
      {
        id: "browser-default-viewport",
        title: "Default viewport",
        description: "Tab size for you and agents. Fill fits the panel; other sizes show the device toolbar.",
        terms: "device phone tablet responsive width height size",
        kind: "custom",
        device: "browserDefaultViewport",
      },
      {
        id: "browser-default-zoom",
        title: "Default zoom",
        description: "Page zoom applied to new browser tabs.",
        terms: "scale percent",
        kind: "choice",
        device: "browserDefaultZoomFactor",
        choices: zooms.map((value) => ({ value, label: `${Math.round(value * 100)}%` })),
      },
      {
        id: "browser-default-appearance",
        title: "Default appearance",
        description: "The color scheme pages are told to prefer. System follows the server's computer.",
        terms: "dark light theme prefers-color-scheme",
        kind: "choice",
        device: "browserDefaultAppearance",
        choices: [
          { value: "system", label: "System" },
          { value: "light", label: "Light" },
          { value: "dark", label: "Dark" },
        ],
      },
    ],
  },
  {
    title: "Recordings",
    entries: [
      {
        id: "browser-recording-frame-rate",
        title: "Frame rate",
        description: "Maximum recording rate. 30 fps saves CPU and storage; 60 fps is smoother.",
        terms: "video fps capture",
        kind: "choice",
        device: "browserRecordingFrameRate",
        choices: [
          { value: 30, label: "30 fps" },
          { value: 60, label: "60 fps" },
        ],
      },
    ],
  },
]);
