"""Bind each shipped Bailian ASR component to its own sources and shared client."""
import hashlib
import json
from pathlib import Path
import tomllib

GROUP = Path("packages/asr-adapters")
LOCK = Path("release/asr-build-lock.json")


def inventory(root, rows):
    base = root / GROUP
    builds = {}
    for row in rows:
        if not row.get("sourceManifest", "").startswith(GROUP.as_posix() + "/"):
            continue
        folder = (root / row["sourceManifest"]).parent
        manifest = json.loads((folder / "manifest.json").read_bytes())
        cargo = tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf8"))
        caps = json.loads((folder / "src/capabilities.json").read_bytes())
        files = {f["path"]: f["sha256"] for f in row["files"]}
        plugin = row["pluginId"]
        if (plugin != manifest["pluginId"] or plugin != caps["pluginId"] or plugin in builds
                or len({row["version"], manifest["version"], caps["pluginVersion"], cargo["package"]["version"]}) != 1
                or manifest["artifactSha256"] != files["package/adapter.wasm"]):
            raise ValueError(f"{plugin}: inconsistent ASR identity or Wasm digest")
        inputs = [base / "Build-InstallCandidate.ps1", base / "check-wav-submit.py",
                  folder / "manifest.json", folder / "manifest.sha256", folder / "README.md",
                  folder / "installation/adapter-install.template.json"]
        for project in (folder, base / "bailian-asr-client"):
            inputs.extend([project / "Cargo.toml", project / "Cargo.lock"])
            inputs.extend(f for f in (project / "src").rglob("*") if f.is_file())
        h = hashlib.sha256()
        for path in sorted(inputs, key=lambda p: p.relative_to(base).as_posix()):
            h.update(path.relative_to(base).as_posix().encode() + b"\0")
            h.update(hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).digest())
        builds[plugin] = dict(version=row["version"], inputsSha256=h.hexdigest(),
                              wasmSha256=files["package/adapter.wasm"],
                              sdkLockSha256=files["sdk-source-lock.json"])
    return builds


def verify(root, rows):
    expected = inventory(root, rows)
    path = root / LOCK
    if not expected and not path.exists():
        return
    actual = json.loads(path.read_bytes()) if path.exists() else {}
    stale = [p for p in sorted(set(actual) | set(expected)) if actual.get(p) != expected.get(p)]
    if stale:
        raise ValueError("Rebuild, version and qualify all affected ASR packages with "
                         "packages/asr-adapters/check-wav-submit.py --qualify: " + ", ".join(stale))
