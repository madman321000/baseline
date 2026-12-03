# Baseline agent entry point

Before changing code, read `.agents/skills/baseline-base/SKILL.md`. It routes tasks to focused skills and source folders. Load only the relevant area guides and expand context when a changed contract crosses an area boundary.

Treat the current source and `justfile` as authoritative. Keep shared invariants in the base skill and area-specific guidance in its selected skill; update those guides when architecture changes.
