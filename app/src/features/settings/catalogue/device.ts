// The pages whose settings are all kept on this device.
import { setting } from "../../../shell/api";
import { onPhone } from "../../../ui";
import { page } from "./types";

const swipes = [
  { value: "settle", label: "Settle" },
  { value: "snooze", label: "Snooze" },
  { value: "pin", label: "Pin" },
  { value: "unread", label: "Mark unread" },
  { value: "none", label: "Nothing" },
];

export const general = page("general", [
  {
    title: "Notifications",
    entries: [
      {
        id: "thread-notifications",
        title: "Thread notifications",
        description: "Get a system alert when a thread finishes, fails, or needs input or approval while Vanish is not in front.",
        terms: "sound alert completion desktop",
        kind: "choice",
        device: "notificationMode",
        choices: [
          { value: "off", label: "Off" },
          { value: "notifications", label: "Notifications" },
          { value: "sound", label: "Sound" },
          { value: "notifications-and-sound", label: "Both" },
        ],
      },
      {
        id: "notifications-only-when-needed",
        title: "Only when a thread needs you",
        description: "Alert for approvals, questions and failures. Finished turns stay quiet.",
        terms: "notification sound quiet completion finished approval input failure",
        kind: "switch",
        device: "notificationsOnlyWhenNeeded",
      },
      {
        id: "in-app-notifications",
        title: "In-app notifications",
        description: "Show a notice in the window when another thread finishes, fails, or needs input or approval while Vanish is in front.",
        terms: "toast popup completion",
        kind: "switch",
        device: "inAppNotificationsEnabled",
      },
    ],
  },
  {
    title: onPhone() ? "List of chats" : "Sidebar",
    entries: [
      {
        id: "project-folders",
        title: "Projects as folders",
        description: "List each project with its workspaces and their threads. Off, all threads are in one list.",
        terms: "group by project workspaces worktrees boring sidebar tree flat classic",
        kind: "switch",
        device: "sidebarProjectFolders",
      },
      {
        id: "project-grouping",
        title: "Project grouping",
        description: "Show the same repository on several servers as one project.",
        terms: "combine matching repositories environments",
        kind: "switch",
        on: "repository",
        off: "separate",
        device: "sidebarProjectGroupingMode",
      },
      {
        id: "navigation-entries",
        title: "Usage in the sidebar",
        description: "Show the button at the bottom of the sidebar that opens Usage. The command palette opens it too.",
        terms: "navigation entries links hide show limits",
        kind: "switch",
        device: "usageInSidebar",
      },
      {
        id: "project-order",
        title: "Project order",
        description: "Choose how projects are ordered, as folders and where you pick one. Moving a folder changes this to Manual.",
        terms: "sort manual created recent",
        kind: "choice",
        device: "sidebarProjectSortOrder",
        choices: [
          { value: "updated_at", label: "Last user message" },
          { value: "created_at", label: "Created at" },
          { value: "manual", label: "Manual" },
        ],
      },
      {
        id: "working-shelf",
        title: "Working section",
        description: "Fold working threads into a section of their own. They return to the top when they need you.",
        terms: "hide running monitoring inbox shelf",
        kind: "switch",
        device: "sidebarWorkingShelfEnabled",
      },
      {
        id: "swipe-left",
        title: "Swipe left",
        description: "What swiping a thread to the left does.",
        terms: "gesture finger settle",
        kind: "choice",
        device: "swipeLeft",
        choices: swipes,
      },
      {
        id: "swipe-right",
        title: "Swipe right",
        description: "What swiping a thread to the right does.",
        terms: "gesture finger snooze",
        kind: "choice",
        device: "swipeRight",
        choices: swipes,
      },
    ],
  },
  {
    title: "Confirmations",
    entries: [
      {
        id: "agents-on-quit",
        title: "Quitting while something runs",
        description: "Choose what happens to agents, scheduled tasks, workflows and connected devices of this computer when you quit. They can go on without the window.",
        terms: "close exit background keep running stop agents work schedule phone",
        kind: "choice",
        device: "agentsOnQuit",
        choices: [
          { value: "ask", label: "Ask" },
          { value: "keep", label: "Let them go on" },
          { value: "stop", label: "Stop them" },
        ],
      },
      {
        id: "quit-shortcut",
        title: "Quit shortcut",
        description: "Ctrl+Q can ask for a second press, so that it does not close Vanish by mistake.",
        terms: "ctrl q hold press twice exit close",
        kind: "choice",
        device: "quitShortcut",
        choices: [
          { value: "once", label: "Press once" },
          { value: "twice", label: "Press twice" },
        ],
      },
      {
        id: "unpin-confirmation",
        title: "Unpin confirmation",
        description: "Ask before a thread leaves the pinned section.",
        kind: "switch",
        device: "confirmThreadUnpin",
      },
      {
        id: "archive-confirmation",
        title: "Archive confirmation",
        description: "Ask for a second click before a thread is archived.",
        kind: "switch",
        device: "confirmThreadArchive",
      },
      {
        id: "delete-confirmation",
        title: "Delete confirmation",
        description: "Ask before a thread and its chat history are deleted.",
        kind: "switch",
        device: "confirmThreadDelete",
      },
      {
        id: "terminal-close-confirmation",
        title: "Terminal close confirmation",
        description: "Ask before a terminal closes and its running processes stop.",
        terms: "delete process shell console",
        kind: "switch",
        device: "confirmTerminalClose",
      },
    ],
  },
  {
    title: "Display",
    entries: [
      {
        id: "usage-limits-show-used",
        title: "Show usage consumed",
        description: "Fill usage limit bars with what is used instead of what is left.",
        terms: "bars direction remaining quota percent",
        kind: "switch",
        device: "usageLimitsShowUsed",
      },
      {
        id: "time-format",
        title: "Time format",
        description: "Choose the clock for times in chats and lists. System default follows your computer.",
        terms: "timestamp locale hour",
        kind: "choice",
        device: "timestampFormat",
        choices: [
          { value: "locale", label: "System default" },
          { value: "12-hour", label: "12-hour" },
          { value: "24-hour", label: "24-hour" },
        ],
      },
    ],
  },
]);

/** The keys that do the other thing for one message, which depend on the send shortcut. */
const otherWay = () =>
  onPhone()
    ? "Holding the send button does"
    : setting("sendShortcut") === "enter"
    ? "Ctrl + Enter does"
    : setting("sendShortcut") === "mod-enter"
      ? "Ctrl + Shift + Enter does"
      : "Ctrl + Enter, or Ctrl + Shift + Enter in a prompt of several lines, does";

export const chat = page("chat", [
  {
    title: "Composer",
    entries: [
      {
        id: "composer-rich-text",
        title: "Rich text composer",
        description: "Show formatted Markdown as you type.",
        terms: "bold italic styled",
        kind: "switch",
        device: "composerRichTextEnabled",
      },
      {
        id: "send-shortcut",
        title: "Send shortcut",
        description: "Choose which keys send a prompt. Enter starts a new line where it does not send.",
        terms: "enter return ctrl multiline",
        kind: "choice",
        device: "sendShortcut",
        choices: [
          { value: "enter", label: "Enter", description: "Shift + Enter starts a new line" },
          { value: "mod-enter-multiline", label: "Ctrl + Enter for multiline prompts", description: "Enter sends a prompt of one line" },
          { value: "mod-enter", label: "Ctrl + Enter always" },
        ],
      },
      {
        id: "resize-image-attachments",
        title: "Resize image attachments",
        description:
          "Scale attached images down to 2000 pixels on the longer side. Off keeps the original up to 10 MB, which some providers refuse in long threads.",
        terms: "downscale original full resolution photo screenshot upload",
        kind: "switch",
        device: "resizeImageAttachments",
      },
      {
        id: "skills-in-slash-menu",
        title: "Show skills in slash menu",
        description: "List skills in the / command menu too. They always appear when you type $.",
        terms: "command dollar",
        kind: "switch",
        device: "showSkillsInSlashMenu",
        advanced: true,
      },
    ],
  },
  {
    title: "Follow-ups",
    entries: [
      {
        id: "follow-up-behavior",
        title: "Follow-up behavior",
        description: () => `Choose what a message does while the agent runs: wait in the queue, or steer the current turn. ${otherWay()} the opposite for one message.`,
        terms: "running turn send default",
        kind: "choice",
        device: "followUpBehavior",
        choices: [
          { value: "queue", label: "Queue" },
          { value: "steer", label: "Steer" },
        ],
      },
    ],
  },
  {
    title: "Subagents and side chats",
    entries: [
      {
        id: "side-thread-open-target",
        title: "Open subagents and side chats in",
        description: () =>
          `Choose where a click opens them. Ctrl-click or middle-click uses the ${setting("sideThreadOpenTarget") === "panel" ? "main view" : "side panel"} instead.`,
        terms: "linked thread right panel",
        kind: "choice",
        device: "sideThreadOpenTarget",
        choices: [
          { value: "panel", label: "Side panel" },
          { value: "main", label: "Main view" },
        ],
      },
      {
        id: "proactive-subagents",
        title: "Open subagents on their own",
        description: "Open the tab Subagents beside the chat when its agent starts one and the window has room. Once you close it in a chat, it stays closed there.",
        terms: "proactive automatically right panel agents",
        kind: "switch",
        device: "proactiveSubagentsEnabled",
      },
    ],
  },
  {
    title: "File links",
    entries: [
      {
        id: "file-link-open-target",
        title: "Open file links in",
        description: "Choose where a click on a file in the chat opens it. The dialog leaves the side panel as it is.",
        terms: "path chip preview popup right panel",
        kind: "choice",
        device: "fileLinkOpenTarget",
        choices: [
          { value: "dialog", label: "Dialog" },
          { value: "panel", label: "Side panel" },
        ],
      },
    ],
  },
  {
    title: "Opening threads",
    entries: [
      {
        id: "open-threads-at-last-user-message",
        title: "Open threads at your last message",
        description: "Show your last message at the top with the reply below it, instead of the end of the chat.",
        terms: "scroll position jump bottom start reading",
        kind: "switch",
        device: "openThreadsAtLastUserMessage",
      },
    ],
  },
  {
    title: "Activity",
    entries: [
      {
        id: "tool-call-visibility",
        title: "Tool calls in chat",
        description: "Choose how much of an agent's commands, edits and searches a chat shows. Approvals, questions and errors always show.",
        terms: "hide work log quiet final answers only",
        kind: "choice",
        device: "toolCallVisibility",
        choices: [
          { value: "showAll", label: "Show all" },
          { value: "hideSuccessful", label: "Hide successful", description: "Failures stay" },
          { value: "hideAll", label: "Hide all" },
          { value: "zen", label: "Zen", description: "Only the final answers" },
        ],
      },
    ],
  },
  {
    title: "Screen reader",
    entries: [
      {
        id: "screen-reader-announcements",
        title: "Screen reader announcements",
        description: "Choose what a screen reader hears from the open thread.",
        terms: "accessibility nvda jaws orca narrator speech read aloud",
        kind: "choice",
        device: "screenReaderAnnouncements",
        choices: [
          { value: "status", label: "Status only", description: "A turn starts, needs you, or ends" },
          { value: "messages", label: "Status and messages", description: "Also what the agent writes on the way" },
          { value: "everything", label: "Everything", description: "Also each step" },
        ],
      },
      {
        id: "screen-reader-window-title",
        title: "Screen reader window title",
        description: "Start the window title with the thread's status and name. The taskbar, shared screens and time trackers see it too.",
        terms: "accessibility nvda jaws orca narrator alt tab taskbar",
        kind: "switch",
        device: "screenReaderWindowTitle",
      },
    ],
  },
]);

export const diffs = page("diffs", [
  {
    title: "Diffs",
    entries: [
      {
        id: "diff-layout",
        title: "Diff layout",
        description: "Show the old and the new text under each other or side by side. The diff's toolbar changes this too.",
        terms: "stacked split unified inline view",
        kind: "choice",
        device: "diffLayout",
        choices: [
          { value: "stacked", label: "Stacked" },
          { value: "split", label: "Split" },
        ],
      },
      {
        id: "hide-whitespace-changes",
        title: "Hide whitespace changes",
        description: "Leave out changes that only touch spaces and line ends when a diff opens.",
        terms: "ignore spaces edits default",
        kind: "switch",
        device: "diffIgnoreWhitespace",
      },
      {
        id: "default-diff-file-state",
        title: "Default diff file state",
        description: "Choose whether files start open or folded when a diff opens.",
        terms: "collapse expand",
        kind: "choice",
        device: "diffFilesCollapsed",
        choices: [
          { value: false, label: "Expanded" },
          { value: true, label: "Collapsed" },
        ],
      },
      {
        id: "diff-color-scheme",
        title: "Diff colors",
        description: "Choose the colors of added and removed lines and of the change counts.",
        terms: "red green blue orange palette colorblind",
        kind: "choice",
        device: "diffColorScheme",
        choices: [
          { value: "red-green", label: "Red & green" },
          { value: "blue-orange", label: "Blue & orange" },
        ],
      },
    ],
  },
  {
    title: "Panels",
    entries: [
      {
        id: "proactive-panels",
        title: "Open changes on their own",
        description: "Open the side panel after a turn that edits at least 3 files or 50 lines. It needs “Save files with each turn” in Threads.",
        terms: "proactive automatically right panel diff",
        kind: "switch",
        device: "proactivePanelsEnabled",
      },
    ],
  },
]);
