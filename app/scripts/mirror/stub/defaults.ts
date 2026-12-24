export const defaults: Record<string, any> = {
  worktreeCleanup: null,
  storageCleanup: { worktreeOnDelete: true, worktreeOnMerge: false, worktreeAfterDays: null, worktreeSettledAfterDays: null, worktreeUnchanged: false, worktreeKeepWhen: "any-local-files", browserArtifactsAfterDays: 30, logsAfterDays: 30 },
  worktreesDirectory: "", deleteOldToolCalls: false, responseStreamingMode: "paragraph", enableProviderUpdateChecks: true, continueThreadsAfterServerUpdate: true, keepAwakeWhileAgentsWork: true,
  enableAgentBrowserAccess: true, enablePreviewTunnel: true, defaultAutoPull: false, defaultProjectScripts: [], defaultModelSelection: null, fallbackModelSelection: null, defaultRuntimeMode: "full-access",
  sidebarAutoSettleAfterDays: 7, idleCompaction: "off", snoozeLimitedThreads: false, autoResumeLimitedThreads: false,
  snoozePresets: [{ kind: "duration", minutes: 60 }, { kind: "evening", minutes: 1080 }, { kind: "tomorrow", minutes: 540 }, { kind: "weekday", weekday: 1, minutes: 540 }],
  threadGroupsEnabled: false, workflowsEnabled: false, workflowSkippedRunsKept: 100, promptSuggestionsEnabled: true, backgroundCompactionEnabled: false, mcpGatewayEnabled: false, eagerMcpServers: [], disabledAgentMcpServers: [],
  sidebarAutoSettleKeepPullRequests: false, sidebarAutoSettleOnMerge: true, backgroundActivity: null, backgroundActivityProfile: "balanced", automaticGitFetchInterval: 30000, providerHealthRefreshInterval: 300000,
  defaultThreadEnvMode: null, newWorktreesStartFromOrigin: true, worktreeSubmodules: null, addProjectBaseDirectory: "", ghqCloneLayout: false,
  textGenerationModelSelection: { instanceId: "codex", model: "gpt-5.4-mini", options: [{ id: "reasoningEffort", value: "low" }] }, threadTitleInstructions: "", branchNamingMode: "static", branchNamePrefix: "vanish", branchNameInstructions: "",
  sourceControlWritingStyle: {}, sourceControlWriterModelSelection: null, observability: {}, secretProviders: {}, mcpServers: {}, disabledSkills: [],
};
