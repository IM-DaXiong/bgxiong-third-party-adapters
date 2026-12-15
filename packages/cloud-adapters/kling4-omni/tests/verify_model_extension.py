"""Exercise the same SDK worker with a real package and a disposable fixture-only extra model."""
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

root = Path(__file__).resolve().parents[1]
sdk = root.parents[3] / "bgxiong-adapter-sdk"
cli, worker = [sdk / "target/debug" / (name + (".exe" if os.name == "nt" else ""))
               for name in ("bgx-adapter-v2", "bgx-adapter-v2-worker")]
fixture = "fixture-next-video"


def check(project):
    result = subprocess.run([cli, "check", "--sdk", sdk, "--worker", worker, "--project", project],
                            capture_output=True, check=True)
    return json.loads(result.stdout)


def change(path, old, new):
    text = path.read_text(encoding="utf8")
    assert old in text, old
    path.write_text(text.replace(old, new, 1), encoding="utf8", newline="\n")


if __name__ == "__main__":
    digest = sha256(worker.read_bytes()).hexdigest()
    before = check(root)
    assert "wasm-capabilities" in before["checks"]
    assert fixture.encode() not in (root / "adapter.wasm").read_bytes()
    with TemporaryDirectory() as tmp:
        project = Path(tmp) / "fixture"
        shutil.copytree(root, project, ignore=shutil.ignore_patterns("target", ".bgx-sdk", "adapter.wasm"))
        registry = Path(".bgx-sdk/cargo-home/registry")
        shutil.copytree(root / registry, project / registry, ignore=shutil.ignore_patterns("src"))
        modes = project / "src/video/modes.rs"
        change(modes, 'STANDARD => Some(', f'"{fixture}" => Some("/omni-video/{fixture}"), STANDARD => Some(')
        change(modes, '"modelIds": [if flash { FLASH } else { STANDARD }]',
               '"modelIds": if flash { vec![FLASH] } else { vec![STANDARD, "' + fixture + '"] }')
        tests = project / "src/tests.rs"
        change(tests, 'let mut host = Fixture {',
               'assert!(contracts::capabilities()["capabilityContracts"].as_array().unwrap().iter().any(|c| '
               'c["localId"] == "kling4-video-text" && c["modelIds"] == json!(["kling-4.0", "' + fixture + '"]))); '
               'let mut host = Fixture {')
        change(tests, '"kling4-video-text",\n        "kling-4.0"', '"kling4-video-text",\n        "' + fixture + '"')

        change(tests, '/omni-video/kling-4.0"', f'/omni-video/{fixture}"')
        subprocess.run(["cargo", "test", "--locked", "--offline", "--lib", "submit_and_query_use_frozen_task"],
                       cwd=project, check=True, env={**os.environ, "CARGO_TARGET_DIR": str(root / "target")})
        subprocess.run([cli, "build", "--sdk", sdk, "--project", project, "--offline"],
                       stdout=subprocess.DEVNULL, check=True)
        after = check(project)
        assert "wasm-capabilities" in after["checks"]
        assert fixture.encode() in (project / "adapter.wasm").read_bytes()
        assert sha256(worker.read_bytes()).hexdigest() == digest
        print(f"Same worker {digest}, new model {fixture} detected, mock submit/query passed.")
