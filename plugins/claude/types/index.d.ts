/** Keep in sync with CompanionState in ../companion.ts. */
export type AgentFiletreeCompanion = { block?: string; autoOpened?: boolean };

declare module "claude-code" {
  interface PluginState {
    "agent-filetree": { companion: AgentFiletreeCompanion };
  }
}
