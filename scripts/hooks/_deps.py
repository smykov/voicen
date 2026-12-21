"""Dependency manifests and their lockfiles: the lockfile rule of the pre-commit hook and
scripts/tw-sec.

A manifest whose dependencies changed must come with its lockfile, when the project keeps
one next to it: an agent that edits `package.json` by hand and never runs the package
manager commits a range nobody resolved, and the dependency audit (which reads lockfiles)
never sees the new package. A manifest edit that leaves the dependencies as they were (a
script, a version, a description) is not a dependency change.

Pure functions over file contents: the caller reads the old and the new text (git or disk).
"""
import json
import os
import re

# manifest basename -> lockfiles that resolve it, in the same directory
LOCKFILES = {
    "package.json": ["package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "pnpm-lock.yaml",
                     "bun.lock", "bun.lockb"],
    "composer.json": ["composer.lock"],
    "pyproject.toml": ["poetry.lock", "uv.lock", "pdm.lock"],
    "Pipfile": ["Pipfile.lock"],
    "Cargo.toml": ["Cargo.lock"],
    "go.mod": ["go.sum"],
    "Gemfile": ["Gemfile.lock"],
    "pubspec.yaml": ["pubspec.lock"],
    "mix.exs": ["mix.lock"],
}
ALL_LOCKFILES = sorted({l for ls in LOCKFILES.values() for l in ls})

_JSON_KEYS = ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies",
              "overrides", "resolutions", "require", "require-dev", "replace", "conflict")
_TOML_KEYS = {
    "pyproject.toml": [("project", "dependencies"), ("project", "optional-dependencies"),
                       ("dependency-groups",), ("tool", "poetry", "dependencies"),
                       ("tool", "poetry", "dev-dependencies"), ("tool", "poetry", "group"),
                       ("tool", "uv")],
    "Cargo.toml": [("dependencies",), ("dev-dependencies",), ("build-dependencies",),
                   ("target",), ("workspace", "dependencies"), ("patch",), ("replace",)],
    "Pipfile": [("packages",), ("dev-packages",)],
}


def is_manifest(path):
    return os.path.basename(path) in LOCKFILES


def is_lockfile(path):
    return os.path.basename(path) in ALL_LOCKFILES


def _code_lines(text, comment):
    out = []
    for line in (text or "").splitlines():
        s = line.split(comment, 1)[0].rstrip() if comment else line.rstrip()
        if s.strip():
            out.append(s)
    return out


def _dig(d, keys):
    for k in keys:
        if not isinstance(d, dict) or k not in d:
            return None
        d = d[k]
    return d


def _pubspec_deps(text):
    keep, out = False, []
    for line in (text or "").splitlines():
        s = line.split("#", 1)[0].rstrip()
        if not s.strip():
            continue
        if not s.startswith((" ", "\t")):
            keep = s.split(":", 1)[0].strip() in ("dependencies", "dev_dependencies",
                                                  "dependency_overrides")
        if keep:
            out.append(s)
    return out


def dependencies(name, text):
    """A comparable value of the manifest's dependency declarations (None: no manifest)."""
    if text is None:
        return None
    if name in ("package.json", "composer.json"):
        try:
            d = json.loads(text)
        except ValueError:
            return ("unparsed", text)
        return {k: d.get(k) for k in _JSON_KEYS if isinstance(d, dict) and k in d}
    if name in _TOML_KEYS:
        try:
            import tomllib
        except ImportError:
            return ("unparsed", _code_lines(text, "#"))
        try:
            d = tomllib.loads(text)
        except ValueError:
            return ("unparsed", text)
        return {".".join(k): _dig(d, k) for k in _TOML_KEYS[name]}
    if name == "go.mod":
        return [l for l in _code_lines(text, "//")
                if not re.match(r"^\s*(module|go|toolchain)\s", l)]
    if name == "pubspec.yaml":
        return _pubspec_deps(text)
    return _code_lines(text, "#")  # Gemfile, mix.exs: any code line


def deps_changed(path, old, new):
    """The manifest at `path` declares other dependencies than before (a new manifest with
    any counts; a deleted one does not)."""
    if new is None:
        return False
    name = os.path.basename(path)
    nd = dependencies(name, new)
    if old is None:
        return bool(nd) and nd != {} and nd != [] and not (isinstance(nd, dict) and not any(nd.values()))
    return dependencies(name, old) != nd


def lockfile_violations(changed, read_old, read_new, exists_new):
    """[(manifest, [expected lockfiles])]: manifests in `changed` whose dependencies changed
    while none of the lockfiles kept next to them changed. `read_old`/`read_new` return a
    file's text or None; `exists_new` says whether a path exists in the new state."""
    changed = set(changed)
    out = []
    for path in sorted(changed):
        if not is_manifest(path):
            continue
        d = os.path.dirname(path)
        locks = [os.path.join(d, l) if d else l for l in LOCKFILES[os.path.basename(path)]]
        kept = [l for l in locks if exists_new(l)]
        if not kept or any(l in changed for l in kept):
            continue
        if deps_changed(path, read_old(path), read_new(path)):
            out.append((path, kept))
    return out
