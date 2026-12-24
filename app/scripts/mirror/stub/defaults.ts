export const defaults: Record<string, any> = {
  worktreeCleanup: null,
  storageCleanup: { worktreeOnDelete: false, worktreeOnMerge: false, worktreeAfterDays: null, worktreeSettledAfterDays: null, worktreeUnchanged: false, worktreeKeepWhen: "uncommitted-changes", browserArtifactsAfterDays: null, logsAfterDays: null },
  worktreesDirectory: "", deleteOldToolCalls: false, responseStreamingMode: "paragraph", enableProviderUpdateChecks: true, continueThreadsAfterServerUpdate: true, keepAwakeWhileAgentsWork: true,
  enableAgentBrowserAccess: true, defaultAutoPull: false, defaultProjectScripts: [], defaultModelSelection: null, fallbackModelSelection: null, defaultRuntimeMode: "full-access",
  sidebarAutoSettleAfterDays: 7, idleCompaction: "onReturn", snoozeLimitedThreads: false, autoResumeLimitedThreads: false,
  snoozePresets: [{ kind: "after", minutes: 60 }, { kind: "after", minutes: 180 }, { kind: "at", day: "today", time: "18:00" }, { kind: "at", day: "tomorrow", time: "09:00" }, { kind: "at", day: "monday", time: "09:00" }],
  threadGroupsEnabled: false, workflowsEnabled: false, workflowSkippedRunsKept: 500, promptSuggestionsEnabled: true, backgroundCompactionEnabled: false, mcpGatewayEnabled: false, eagerMcpServers: [], disabledAgentMcpServers: [],
  sidebarAutoSettleKeepPullRequests: false, sidebarAutoSettleOnMerge: true, backgroundActivity: { schemaVersion: 1, profile: "balanced", overrides: {} }, backgroundActivityProfile: "balanced", automaticGitFetchInterval: 30000, providerHealthRefreshInterval: 300000,
  defaultThreadEnvMode: "local", newWorktreesStartFromOrigin: true, worktreeSubmodules: "recursive", addProjectBaseDirectory: "", ghqCloneLayout: false,
  textGenerationModelSelection: { instanceId: "codex", model: "gpt-6-luna", options: [{ id: "reasoningEffort", value: "low" }] }, threadTitleInstructions: "", branchNamingMode: "static", branchNamePrefix: "vanish", branchNameInstructions: "",
  sourceControlWritingStyle: { mode: "repo_conventions", customInstructions: "" }, sourceControlWriterModelSelection: null, observability: {}, secretProviders: {}, mcpServers: {}, disabledSkills: [],
};
