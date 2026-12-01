// T-177 (invariant I2, characterization of E1 from T-050, decisions #77): the gate's own run
// asserts, on Playwright's resolved config, that it serves a build it made itself: no reuse of
// a server that happens to listen, a strict private port, a run-private build directory. The
// opt-in scripts/ci/e2e-build-race.sh pins the same E1 by behaviour; this test pins the
// configuration in every gate run at no extra cost (no second build, no fixed port).
//
// Bite check (docs/tasks/T-177.mutants/): reuseExistingServer: true, or `--strictPort` dropped
// from the preview command, or the build directory or the port not the run's own, turns it red.
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve, sep } from "node:path";
import { expect, test } from "@playwright/test";
import globalTeardown from "./support/global-teardown";

// T-253 (docs/decisions/ui-e2e.md E1, widened: every path a run writes or clears is run-private).
// Playwright cleans a project's outputDir at the start of a run and keeps each worker's
// `.playwright-artifacts-<n>` (traces) under it, so two runs sharing `<root>/test-results` delete
// each other's trace files mid-test (ENOENT on browserContext.close). Each run needs its own.
//
// Bite check (T-253 `## Tests`): outputDir left unset (the shared <root>/test-results), a
// constant `test-results/run`, an outputDir not under test-results/, or one removed by
// globalTeardown turns a test below red.
test("every project writes its output to this run's own directory, never the shared test-results", () => {
  const info = test.info();
  const shared = resolve("test-results");
  const own = resolve(info.project.outputDir);
  expect(own, "outputDir is not the default <root>/test-results every run shares").not.toBe(shared);
  expect(own.startsWith(shared + sep), `outputDir ${own} lies under ${shared}`).toBe(true);
  const name = own.slice(shared.length + 1);
  expect(name, "outputDir is one run-<pid namespace>-<runner pid>-XXXXXX directory").toMatch(
    /^run-\d+-\d+-[^/\\]+$/,
  );
  if (!process.env.BASE_URL) {
    // Distinct per run: the name carries the runner's pid, which the runner hands to its workers.
    const owner = process.env.VOICEN_E2E_OUT_DIR_OWNER;
    expect(owner, "the runner's pid is known to the workers").toMatch(/^\d+$/);
    expect(name.split("-")[2], "the directory belongs to this run's runner").toBe(owner);
  }
});

test("global teardown removes the run's build directory but keeps the output directory (traces survive)", () => {
  const base = mkdtempSync(join(tmpdir(), "voicen-teardown-"));
  const saved = {
    dir: process.env.VOICEN_E2E_OUT_DIR,
    owner: process.env.VOICEN_E2E_OUT_DIR_OWNER,
    results: process.env.VOICEN_E2E_RESULTS_DIR,
  };
  try {
    const build = join(base, "build");
    const output = join(base, "test-results", "run-1-2-abcdef");
    mkdirSync(join(output, ".playwright-artifacts-0", "traces"), { recursive: true });
    mkdirSync(build, { recursive: true });
    writeFileSync(join(output, ".playwright-artifacts-0", "traces", "t.trace"), "x");
    process.env.VOICEN_E2E_OUT_DIR = build;
    process.env.VOICEN_E2E_OUT_DIR_OWNER = String(process.pid);
    // The output directory reaches the teardown both ways it could: the projects' outputDir
    // and the runner's env (VOICEN_E2E_RESULTS_DIR); neither may be removed.
    process.env.VOICEN_E2E_RESULTS_DIR = output;
    const config = { rootDir: base, projects: [{ outputDir: output }] };
    (globalTeardown as (c: unknown) => void)(config);
    expect(existsSync(build), "the run's own build directory is removed").toBe(false);
    expect(
      existsSync(join(output, ".playwright-artifacts-0", "traces", "t.trace")),
      "a retain-on-failure trace in the output directory survives the teardown",
    ).toBe(true);
  } finally {
    if (saved.dir === undefined) delete process.env.VOICEN_E2E_OUT_DIR;
    else process.env.VOICEN_E2E_OUT_DIR = saved.dir;
    if (saved.owner === undefined) delete process.env.VOICEN_E2E_OUT_DIR_OWNER;
    else process.env.VOICEN_E2E_OUT_DIR_OWNER = saved.owner;
    if (saved.results === undefined) delete process.env.VOICEN_E2E_RESULTS_DIR;
    else process.env.VOICEN_E2E_RESULTS_DIR = saved.results;
    rmSync(base, { recursive: true, force: true });
  }
});

test("the gate config serves a private build: no reuse, strict private port, run-private outDir", () => {
  const info = test.info();
  const { webServer } = info.config;
  const baseURL = info.project.use.baseURL;
  if (process.env.BASE_URL) {
    // An external server is named explicitly: then the config has no webServer at all.
    expect(webServer, "BASE_URL names the server, so Playwright starts none").toBeNull();
    return;
  }

  expect(webServer, "without BASE_URL the config starts its own server").not.toBeNull();
  const port = process.env.VOICEN_E2E_PORT;
  expect(port, "the run picked its own port").toMatch(/^\d+$/);
  expect(webServer!.reuseExistingServer, "a server that already listens is never reused").toBe(false);
  expect(webServer!.command, "the preview takes the run's port and fails if it is taken").toContain(
    `--port ${port} --strictPort`,
  );
  expect(baseURL, "the tests talk to the port the preview serves").toBeTruthy();
  expect(webServer!.url, "the server is awaited where the tests go").toBe(baseURL);
  expect(new URL(baseURL!).port, "baseURL carries the run's port").toBe(port);

  const outDir = process.env.VOICEN_E2E_OUT_DIR ?? "";
  const e2eRoot = resolve("target", "e2e") + sep;
  expect(resolve(outDir).startsWith(e2eRoot), `the build directory ${outDir} is under target/e2e`).toBe(true);
  expect(resolve(outDir).slice(e2eRoot.length), "the build directory is this run's own").toMatch(
    /^run-\d+-\d+-[^/\\]+$/,
  );
});
