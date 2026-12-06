# Documentation rules

Walk this router as a checklist: edit every doc whose exit matches your change.

## Routing

```router
@changing-documentation: Changing documentation
  > docs
docs: Edit every doc the change affects
  agent entry file: rules every change needs > agents-md
  domain terms > context
  what the project is, for newcomers > readme
  the docs index > docs-readme
  the system map and its modules > architecture
  setup, tasks, private servers, fixtures > development
  feature parity rows > parity
  settled decisions > adr
  this router and its landscape > documentation-rules
  Rust rules > rust-rules
  TUI rules > tui-rules
  OpenCode integration rules > opencode-integration
  testing rules > testing-rules
agents-md: Edit AGENTS.md
  > done
context: Edit CONTEXT.md
  > done
readme: Edit README.md
  > done
docs-readme: Edit docs/README.md
  > done
architecture: Edit docs/ARCHITECTURE.md
  > done
development: Edit docs/DEVELOPMENT.md
  > done
parity: Edit docs/parity.md
  > done
adr: Edit docs/adr/
  > done
documentation-rules: Edit docs/agents/documentation-rules.md
  > done
rust-rules: Edit docs/agents/rust-rules.md
  > done
tui-rules: Edit docs/agents/tui-rules.md
  > done
opencode-integration: Edit docs/agents/opencode-integration.md
  > done
testing-rules: Edit docs/agents/testing-rules.md
  > done
done!: Docs current
```

## The doc landscape

- **`AGENTS.md`**: the entry file agents load first; the rules every change needs and the
  routing to rule files. See [agents-md](references/agents-md.md).
- **`CONTEXT.md`**: the domain glossary. See [context](references/context.md).
- **`README.md`**: what agent-filetree is, for anyone landing on the repo. See
  [readme](references/readme.md).
- **`docs/README.md`**: the index of `docs/`. See
  [docs-readme](references/docs-readme.md).
- **`docs/ARCHITECTURE.md`**: the system map, one section per component. See
  [architecture](references/architecture.md).
- **`docs/DEVELOPMENT.md`**: setup, mise tasks, private servers and fixtures, for
  contributors. See [development](references/development.md).
- **`docs/parity.md`**: the parity checklist against claude-code-filetree. See
  [parity](references/parity.md).
- **`docs/adr/`**: architecture decision records, one per settled decision. See
  [adr](references/adr.md).
- **`docs/agents/documentation-rules.md`**: this router and landscape. See
  [documentation-rules](references/documentation-rules.md).
- **`docs/agents/rust-rules.md`**: rules for the Rust crates. See
  [agent-rules](references/agent-rules.md).
- **`docs/agents/tui-rules.md`**: rules for the terminal UI. See
  [agent-rules](references/agent-rules.md).
- **`docs/agents/opencode-integration.md`**: rules for the OpenCode adapter and plugins.
  See [agent-rules](references/agent-rules.md).
- **`docs/agents/testing-rules.md`**: rules for tests and fixtures. See
  [agent-rules](references/agent-rules.md).

## The maintenance rule

Adding, removing or renaming a doc updates, in the same change, its exit and bullet here,
its pointer file under `references/` (the shared `references/agent-rules.md` for a rule
file), and for a rule file its `AGENTS.md` exit. `mise run docs-map` fails until it does.
