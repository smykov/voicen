# Progress report: what this repository adds

- No project progress command existed before; the generic report is the only one.
- Area `ci` (report only, not a configured area): tasks whose `analysis.seam` names `.github/`, `scripts/`, `.claude/`, `.mcp.json`, `docs/process/`, `ci.yml` or the contour workflows before any other path. A seam that starts with `src-tauri/` or `crates/` is `core`. Without these rules such tasks were counted as `core` / `ui` because their text names the area, or were left unassigned.
- `areas` in `progress.json` pins three tasks whose seam opens with a CI path in prose although their work is core code (T-006, T-172, T-244).
- Milestone = the minimum release 1 of `docs/plan.md` (decisions #62): stages 0, 1 and 4. Stages 2 and 3 are release 1.x.
- Sources left out: `specs/*/tasks.md` (their items have task records via `design_ref`), `docs/sprints/` (already read as sprints).
