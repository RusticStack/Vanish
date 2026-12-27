// The pages whose settings the servers keep, all or most of them.
import { page, type Choice } from "./types";

const permissions: readonly Choice[] = [
  { value: "approval-required", label: "Supervised", description: "Asks before commands and file changes" },
  { value: "auto-accept-edits", label: "Auto-accept edits", description: "Edits without asking, asks before other actions" },
  { value: "auto", label: "Auto", description: "The provider decides which actions are routine" },
  { value: "full-access", label: "Full access", description: "Runs commands and edits without asking" },
];

export const threads = page("threads", [
  {
    title: "New projects",
    entries: [
      {
        id: "add-project-starts-in",
        title: "Add project starts in",
        description: "Choose the folder that opens when you add a project. Empty means your home folder.",
        terms: "base directory browser path",
        kind: "text",
        placeholder: "~/",
        server: "addProjectBaseDirectory",
      },
      {
        id: "ghq-clone-layout",
        title: "Clone into host folders",
        description: "Put clones into github.com/owner/repo under that folder, like ghq does.",
        terms: "destination owner repository root layout",
        kind: "switch",
        server: "ghqCloneLayout",
      },
    ],
  },
  {
    title: "New threads",
    entries: [
      {
        id: "default-model",
        title: "Model",
        description: "Choose the model that new threads start with.",
        terms: "default provider reasoning effort project",
        kind: "custom",
        server: "defaultModelSelection",
      },
      {
        id: "default-permissions",
        title: "Permissions",
        description: "Choose what agents in new threads may do without asking.",
        terms: "runtime mode supervised approvals auto accept full access",
        kind: "choice",
        choices: permissions,
        server: "defaultRuntimeMode",
      },
      {
        id: "new-threads",
        title: "Workspace",
        description: "Choose where new threads work: in the project's own folder, or in a new worktree beside it. A repository's project file can decide it.",
        terms: "default mode draft local",
        kind: "choice",
        choices: [
          { value: "local", label: "Local", description: "The project's own folder" },
          { value: "worktree", label: "New worktree" },
        ],
        server: "defaultThreadEnvMode",
      },
    ],
  },
  {
    title: "Groups",
    entries: [
      {
        id: "thread-groups",
        title: "Thread groups",
        description: "Keep the threads that an agent starts, and forks, with the thread they come from. A thread's menu puts others into a group.",
        terms: "related sidebar organize topic projects forks subagents parent nested",
        kind: "switch",
        server: "threadGroupsEnabled",
      },
      {
        id: "thread-group-tint",
        title: "Group color background",
        description: "Color a thread group and its threads with the group's icon color.",
        terms: "tint colour highlight sidebar",
        kind: "switch",
        device: "sidebarThreadGroupTint",
      },
    ],
  },
  {
    title: "Checkpoints",
    entries: [
      {
        id: "checkpoints",
        title: "Save files with each turn",
        description: "Keep a copy of the files as each turn leaves them, for “Revert files too” and the changes of a single turn. Off, your own commits are the way back.",
        terms: "checkpoint snapshot revert undo rewind git disk space enable disable",
        kind: "switch",
        server: "checkpointsEnabled",
      },
    ],
  },
  {
    title: "Snooze",
    entries: [
      {
        id: "snooze-options",
        title: "Snooze options",
        description: "Choose what every snooze menu offers, soonest first. A weekday means the next one after today.",
        terms: "presets times later tonight tomorrow next week remind",
        kind: "custom",
        server: "snoozePresets",
      },
    ],
  },
  {
    title: "Usage limits",
    entries: [
      {
        id: "auto-resume-limited-threads",
        title: "Resume after usage limits",
        description: "Continue threads by themselves when their usage limit resets. You can turn it off in each thread.",
        terms: "quota rate recover",
        kind: "switch",
        server: "autoResumeLimitedThreads",
      },
      {
        id: "snooze-limited-threads",
        title: "Snooze until limits reset",
        description: "Put threads that hit a usage limit to sleep until it resets.",
        terms: "quota rate wake recover",
        kind: "switch",
        server: "snoozeLimitedThreads",
      },
    ],
  },
  {
    title: "Auto-settle",
    entries: [
      {
        id: "auto-settle-merged-threads",
        title: "Auto-settle merged threads",
        description: "Settle a thread when its pull request merges. Closed pull requests always settle it.",
        terms: "automatically sidebar",
        kind: "switch",
        server: "sidebarAutoSettleOnMerge",
      },
      {
        id: "auto-settle-inactive-threads",
        title: "Auto-settle inactive threads",
        description: "Settle threads without activity for this many days. New activity brings them back.",
        terms: "inactivity timeout automatically sidebar",
        kind: "days",
        min: 1,
        max: 90,
        start: 7,
        server: "sidebarAutoSettleAfterDays",
      },
      {
        id: "keep-threads-with-pull-requests",
        title: "Keep threads with a PR",
        description: "Leave threads with an open pull request alone, however long they are inactive.",
        terms: "pull request inactivity",
        kind: "switch",
        server: "sidebarAutoSettleKeepPullRequests",
      },
    ],
  },
  {
    title: "Text generation",
    entries: [
      {
        id: "text-generation-model",
        title: "Text generation model",
        description: "Choose the model that writes thread titles and other short texts. Source control has its own.",
        terms: "generated content provider",
        kind: "custom",
        server: "textGenerationModelSelection",
      },
      {
        id: "prompt-suggestions",
        title: "Suggest next prompt",
        description: "Show a likely next message in the empty composer after a turn; Tab takes it. Each one is an extra request on your plan.",
        terms: "tab complete autocomplete predict ghost text",
        kind: "switch",
        server: "promptSuggestionsEnabled",
      },
      {
        id: "thread-title-instructions",
        title: "Thread title instructions",
        description: "Add your own wishes to the request that names a thread.",
        terms: "generated prompt custom style rename regenerate",
        kind: "text",
        lines: true,
        placeholder: "Keep titles to a few words. Lead with the main subject.",
        server: "threadTitleInstructions",
        advanced: true,
      },
      {
        id: "response-streaming",
        title: "Response streaming",
        description: "Choose when an answer appears in the chat.",
        terms: "output token buffered wait turn",
        kind: "choice",
        choices: [
          { value: "turn", label: "Whole turn", description: "When the turn is done" },
          { value: "paragraph", label: "By paragraph", description: "As each paragraph is done" },
        ],
        server: "responseStreamingMode",
        advanced: true,
      },
    ],
  },
]);

export const sourceControl = page("source-control", [
  {
    title: "Repositories",
    entries: [
      {
        id: "automatic-pull",
        title: "Automatically pull",
        description: "Keep the default branch up to date while its folder has no changes or commits of its own.",
        terms: "auto current checkout fast forward upstream",
        kind: "switch",
        server: "defaultAutoPull",
      },
    ],
  },
  {
    title: "Commits",
    entries: [
      {
        id: "source-control-writing-style",
        title: "Commit messages",
        description: "Choose how generated commit messages are written.",
        terms: "repository conventions conventional commits custom instructions writing style",
        kind: "custom",
        server: "sourceControlWritingStyle.mode",
      },
      {
        id: "source-control-writer-model",
        title: "Writer model",
        description: "Choose the model for commit messages and branch names.",
        terms: "generation provider commit",
        kind: "custom",
        server: "sourceControlWriterModelSelection",
        advanced: true,
      },
    ],
  },
]);

export const worktrees = page("worktrees", [
  {
    title: "Creation",
    entries: [
      {
        id: "start-from-origin",
        title: "Start from remote",
        description: "Start new worktrees from the newest commit on the server's copy of the branch instead of yours. Yours is used where there is none.",
        terms: "origin latest fetched branch local",
        kind: "switch",
        server: "newWorktreesStartFromOrigin",
      },
      {
        id: "worktree-submodules",
        title: "Submodules",
        description: "Choose which git submodules a new worktree gets. A repository's project file can decide it.",
        terms: "init recursive top-level none",
        kind: "choice",
        choices: [
          { value: "recursive", label: "All, nested ones too" },
          { value: "top-level", label: "Top level only" },
          { value: "none", label: "None" },
        ],
        server: "worktreeSubmodules",
      },
      {
        id: "storage-worktrees-location",
        title: "Worktree location",
        description: "Choose the folder for new worktrees, on any drive. Existing ones stay where they are. Empty means the app's data folder.",
        terms: "directory path external disk",
        kind: "text",
        placeholder: "Default",
        server: "worktreesDirectory",
        advanced: true,
      },
    ],
  },
  {
    title: "Branches",
    entries: [
      {
        id: "worktree-branch-naming",
        title: "Worktree branch naming",
        description: "Choose how the branch of a new worktree is named from your first message.",
        terms: "static semantic prefix custom prompt feat fix refactor chore",
        kind: "custom",
        server: "branchNamingMode",
      },
    ],
  },
  {
    title: "Cleanup",
    entries: [
      {
        id: "storage-worktrees",
        title: "Delete worktrees with deleted threads",
        description: "Remove a thread's worktree when the thread is deleted. Worktrees with local changes stay.",
        terms: "disk storage automatic cleanup archived",
        kind: "switch",
        server: "storageCleanup.worktreeOnDelete",
      },
      {
        id: "storage-worktrees-merged",
        title: "Delete merged worktrees",
        description: "Remove a worktree when its pull request is merged and its commits are in the default branch.",
        terms: "disk storage automatic cleanup",
        kind: "switch",
        server: "storageCleanup.worktreeOnMerge",
      },
      {
        id: "storage-worktrees-inactive",
        title: "Delete inactive worktrees",
        description: "Remove a worktree when its threads were inactive for this many days. Branches and chats stay.",
        terms: "disk storage automatic cleanup old retention",
        kind: "days",
        min: 1,
        max: 365,
        start: 30,
        server: "storageCleanup.worktreeAfterDays",
      },
      {
        id: "storage-worktrees-settled",
        title: "Delete settled worktrees",
        description: "Remove a worktree this many days after its thread settled. With 0 it goes at the next cleanup. Branches and chats stay.",
        terms: "disk storage automatic cleanup retention",
        kind: "days",
        min: 0,
        max: 365,
        start: 7,
        server: "storageCleanup.worktreeSettledAfterDays",
        advanced: true,
      },
      {
        id: "storage-worktrees-unchanged",
        title: "Delete unchanged worktrees",
        description: "Remove a worktree that has no commits beyond the default branch.",
        terms: "disk storage automatic cleanup",
        kind: "switch",
        server: "storageCleanup.worktreeUnchanged",
        advanced: true,
      },
      {
        id: "storage-worktree-keep-when",
        title: "Keep worktrees with local changes",
        description: "Choose which local files protect a worktree from cleanup. All others are deleted with it.",
        terms: "uncommitted untracked ignored env build output",
        kind: "choice",
        choices: [
          { value: "any-local-files", label: "Any local files", description: "Also ignored ones, except node_modules" },
          { value: "uncommitted-changes", label: "Uncommitted changes", description: "Edits and new files; ignored ones such as .env go" },
          { value: "tracked-changes", label: "Edits only", description: "New and ignored files such as .env go" },
        ],
        server: "storageCleanup.worktreeKeepWhen",
        advanced: true,
      },
    ],
  },
]);

export const maintenance = page("maintenance", [
  {
    title: "Updates",
    entries: [
      {
        id: "provider-update-checks",
        title: "Provider update checks",
        description: "Look for newer versions and models of the installed agent programs. When off, new models may be missing.",
        terms: "installed cli available codex claude antigravity",
        kind: "switch",
        server: "enableProviderUpdateChecks",
      },
      {
        id: "continue-threads-after-server-update",
        title: "Continue threads after restarts",
        description: "Continue interrupted threads after an update, a crash or a restart of the computer.",
        terms: "resume running active work reboot machine automatically",
        kind: "switch",
        server: "continueThreadsAfterServerUpdate",
      },
    ],
  },
  {
    title: "Background activity",
    entries: [
      {
        id: "background-activity",
        title: "Background activity",
        description: "Choose how often the server refreshes Git and checks the providers while you do something else.",
        terms: "balanced performance battery saver git fetch interval provider health power idle",
        kind: "custom",
        server: "backgroundActivity",
      },
      {
        id: "autostart",
        title: "Start the server with its computer",
        description: "The server starts when you sign in to its computer, and again after a crash. Scheduled tasks run, and your other devices reach it, while the app is closed.",
        terms: "service login boot background autostart task scheduler systemd",
        kind: "custom",
      },
      {
        id: "keep-awake-while-agents-work",
        title: "Keep awake while agents work",
        description: "Keep the computer from going to sleep while an agent works. Closing the lid still puts it to sleep.",
        terms: "caffeinate prevent power laptop inhibit",
        kind: "switch",
        server: "keepAwakeWhileAgentsWork",
      },
    ],
  },
  {
    title: "Artifacts and logs",
    entries: [
      {
        id: "storage-artifacts",
        title: "Delete old browser artifacts",
        description: "Delete saved browser pictures after this many days. Older links to them no longer open.",
        terms: "disk storage screenshots captures cleanup retention",
        kind: "days",
        min: 1,
        max: 365,
        start: 30,
        server: "storageCleanup.browserArtifactsAfterDays",
      },
      {
        id: "storage-logs",
        title: "Delete old rotated logs",
        description: "Delete finished log files after this many days. The current ones stay.",
        terms: "disk storage cleanup retention",
        kind: "days",
        min: 1,
        max: 365,
        start: 30,
        server: "storageCleanup.logsAfterDays",
      },
    ],
  },
  {
    title: "Cleanup",
    entries: [
      {
        id: "storage-delete-now",
        title: "Delete now",
        description: "Run the cleanup rules of this page and of Worktrees at once.",
        terms: "storage run results report removed kept failed",
        kind: "custom",
      },
    ],
  },
  {
    title: "Diagnostics",
    entries: [
      {
        id: "diagnostics",
        title: "Diagnostics",
        description: "Look at a server's processes, resource use and logs.",
        terms: "history failures cpu memory monitor timeline versions",
        kind: "custom",
      },
    ],
  },
]);

export const labs = page("labs", [
  {
    title: "Beta",
    entries: [
      {
        id: "boring-sidebar",
        title: "Boring sidebar (group by project)",
        description: "Show threads in a folder for each project. Pinned threads stay on top, snoozed and settled ones at the bottom.",
        terms: "folders tree classic",
        kind: "switch",
        device: "boringSidebarEnabled",
      },
      {
        id: "boring-sidebar-multiline",
        title: "Two-line folder rows",
        description: "Show the threads in those folders on two lines: the title, then the branch and other details.",
        terms: "boring sidebar multiline branch details",
        kind: "switch",
        device: "boringSidebarMultilineRows",
      },
      {
        id: "thread-popout-windows",
        title: "Thread pop-out windows",
        description: "Let a thread open in its own window, from its title or its right-click menu.",
        terms: "detach floating standalone",
        kind: "switch",
        device: "threadPopoutWindowsEnabled",
      },
      {
        id: "workflows-beta",
        title: "Workflows",
        description: "Run multi-step workflows from files in the server's workflows folder. While off, nothing in it runs.",
        terms: "durable runs automation steps schedule webhook",
        kind: "switch",
        server: "workflowsEnabled",
      },
      {
        id: "workflow-skipped-runs",
        title: "Skipped runs kept",
        description: "Choose how many skipped runs each workflow keeps in its history. Runs that did something always stay.",
        terms: "retention delete old webhook",
        kind: "number",
        min: 0,
        max: 10_000,
        unit: "runs",
        server: "workflowSkippedRunsKept",
      },
      {
        id: "background-compaction-beta",
        title: "Background compaction",
        description: "Summarize a long Codex thread while the agent goes on, instead of a pause when its context is full.",
        terms: "compact context window summarize codex",
        kind: "switch",
        server: "backgroundCompactionEnabled",
      },
      {
        id: "mcp-gateway-beta",
        title: "MCP gateway",
        description: "Let Vanish sign in to MCP servers for all agents and start command servers only when they are used. Changes apply when an agent restarts.",
        terms: "oauth token claude codex connector proxy",
        kind: "switch",
        server: "mcpGatewayEnabled",
      },
      {
        id: "delete-old-tool-calls",
        title: "Delete old tool calls",
        description: "Delete tool calls and reasoning of threads idle for 30 days (subagents: 2 days) for good, once the database is over 1 GiB. Messages stay.",
        terms: "database size disk storage cleanup retention output",
        kind: "switch",
        server: "deleteOldToolCalls",
      },
    ],
  },
]);
