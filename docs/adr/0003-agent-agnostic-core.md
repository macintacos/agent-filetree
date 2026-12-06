# Agent-agnostic core

The model lives in an agent-agnostic core crate, `crates/core`, that consumes normalized
events (Activity, Focus and Gap) from per-agent adapters. The MVP ships the OpenCode
adapter only. A Claude Code adapter is its own follow-up epic, and the core keeps Claude
Code fixtures as contract tests so that adapter can be added without changing the core.
