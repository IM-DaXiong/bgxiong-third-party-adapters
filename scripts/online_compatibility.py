"""Previously published package bytes retained for an older host's online catalog."""
import hashlib
import io
import json
import re
import zipfile


def retained_rows(root):
    path = root / "release/online-compatibility-packages.json"
    if not path.is_file():
        return []
    data = json.loads(path.read_bytes())
    if data.get("schemaVersion") != 1:
        raise ValueError("Invalid compatibility package lock")
    return data["packages"]


def retained_files(root, row, directories):
    name = f"{row['pluginId']}-{row['version']}.zip"
    if not re.fullmatch(r"[a-z0-9._-]+-[0-9]+\.[0-9]+\.[0-9]+\.zip", name):
        raise ValueError("Invalid compatibility package name")
    pins = json.loads((root / "release/cdn-published.json").read_bytes())["files"]
    path = next((directory / name for directory in directories if (directory / name).is_file()), None)
    if path is None:
        raise ValueError(f"Restore the published compatibility ZIP: {name}")
    data = path.read_bytes()
    if pins.get(name) != {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}:
        raise ValueError(f"Published compatibility ZIP digest mismatch: {name}")
    expected = {item["path"]: item["sha256"] for item in row["files"]}
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        if len(archive.namelist()) != len(expected) or set(archive.namelist()) != set(expected):
            raise ValueError(f"Invalid compatibility ZIP inventory: {name}")
        files = [(p, archive.read(p)) for p in sorted(expected)]
    if any(hashlib.sha256(content).hexdigest() != expected[p] for p, content in files):
        raise ValueError(f"Compatibility ZIP content differs from release lock: {name}")
    return name, files
