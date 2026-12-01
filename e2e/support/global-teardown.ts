// Global teardown of playwright.config.ts (T-050): removes the run-private build directory
// the runner created for its webServer. A directory given from outside (VOICEN_E2E_OUT_DIR
// set before the run) is not this run's and stays. The run's output directory
// (VOICEN_E2E_RESULTS_DIR, the projects' outputDir) is never removed here: retain-on-failure
// traces are read after the run; the next run's start sweeps it (T-253, docs/decisions/ui-e2e.md E1).
import { rmSync } from "node:fs";

export default function globalTeardown(): void {
  const dir = process.env.VOICEN_E2E_OUT_DIR;
  if (dir && process.env.VOICEN_E2E_OUT_DIR_OWNER === String(process.pid)) {
    rmSync(dir, { recursive: true, force: true });
  }
}
