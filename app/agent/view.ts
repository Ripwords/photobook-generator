/**
 * The only shape of a book a model is shown: `agent::view` in Rust, built
 * there because Rust holds the per-photo features. The types are generated
 * from it (`bun run gen:types`). Pinned against
 * `tests/fixtures/wire/agent-view.json` from both languages.
 */

export type { AgentOpening, AgentPhoto, AgentSlot, AgentView } from "~/types/generated";
