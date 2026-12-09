/** The companion's state in $.state, which outlives a reload; session.load carries it into each new session. */
export type AgentFiletreeCompanion = {
  /** The companion's Rex block id while its split is open. */
  block?: string;
  /** Set once autoOpen has fired, because a reload (a /config change) runs session.start again. */
  autoOpened?: boolean;
};

declare module "claude-code" {
  interface PluginState {
    "agent-filetree": { companion: AgentFiletreeCompanion };
  }
}
