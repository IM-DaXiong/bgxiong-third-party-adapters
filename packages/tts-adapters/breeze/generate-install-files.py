"""Freeze Breeze install members from provisioning, lockfile and the pinned model revision."""
from __future__ import annotations

import hashlib
import json
import urllib.error
import urllib.request
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
REVISION = "3e28c5151381a722f1d8661b4118c298caa77aa4"
UA = {"User-Agent": "bgxiong-breeze-install-files"}
MODEL_FILES = [
    "audio_tokenizer/config.json",
    "audio_tokenizer/configuration.json",
    "audio_tokenizer/model.safetensors",
    "audio_tokenizer/preprocessor_config.json",
    "config.json",
    "generation_config.json",
    "model-00001-of-00002.safetensors",
    "model-00002-of-00002.safetensors",
    "model.safetensors.index.json",
    "special_tokens_map.json",
    "tokenizer.json",
    "tokenizer_config.json",
]
MODEL_LFS = {
    "audio_tokenizer/model.safetensors": (
        682293092,
        "836b7b357f5ea43e889936a3709af68dfe3751881acefe4ecf0dbd30ba571258",
    ),
    "model-00001-of-00002.safetensors": (
        4961989890,
        "abf813781256e10cbe81f2dbb415f897556225d4dfa0282d67aa8ea164e114a9",
    ),
    "model-00002-of-00002.safetensors": (
        2004567152,
        "36aa73b1a11361e1774db90d9c63c63303b294c022de112aa51904d940edcef1",
    ),
    "tokenizer.json": (
        33386945,
        "d3ec9ac3eb2392389b9f5112e85d8b43316494addb587ba7b7a9d61eac23af96",
    ),
}


def read(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


def write(path: Path, value) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")


def fetch_json(urls: list[str]):
    last = None
    for url in urls:
        try:
            request = urllib.request.Request(url, headers=UA)
            with urllib.request.urlopen(request, timeout=60) as response:
                return json.loads(response.read().decode("utf-8"))
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as error:
            last = error
    raise RuntimeError(f"JSON fetch failed: {urls[0]}: {last}")


def fetch_bytes(url: str) -> bytes:
    request = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(request, timeout=120) as response:
        return response.read()


def head(url: str):
    request = urllib.request.Request(url, method="HEAD", headers=UA)
    return urllib.request.urlopen(request, timeout=60)


def lock_map() -> dict[str, tuple[str, str]]:
    rows = {}
    for line in (SOURCE / "companion/requirements.lock.txt").read_text(encoding="utf-8-sig").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        name, version = line.split("==", 1)
        rows[name.lower().replace("_", "-")] = (name, version)
    return rows


def parse_wheel(filename: str) -> tuple[str, str]:
    if not filename.endswith(".whl"):
        raise RuntimeError(f"Not a wheel: {filename}")
    parts = filename[:-4].split("-")
    if len(parts) < 5:
        raise RuntimeError(f"Wheel name is incomplete: {filename}")
    return parts[0], parts[1]


def pytorch_wheel(filename: str) -> dict:
    encoded = filename.replace("+", "%2B")
    official = f"https://download.pytorch.org/whl/cu128/{encoded}"
    with head(official) as response:
        sha = (response.headers.get("x-amz-meta-checksum-sha256") or "").lower()
        size = int(response.headers["Content-Length"])
    if len(sha) != 64:
        raise RuntimeError(f"PyTorch wheel missing sha256: {filename}")
    sources = []
    for url in (
        f"https://mirrors.aliyun.com/pytorch-wheels/cu128/{encoded}",
        official,
    ):
        try:
            with head(url) as response:
                if int(response.headers.get("Content-Length") or 0) == size:
                    sources.append({
                        "url": url,
                        "kind": "mirror" if "aliyun.com" in url else "official",
                    })
        except urllib.error.URLError:
            if url == official:
                raise
    if not sources:
        sources.append({"url": official, "kind": "official"})
    return {"bytes": size, "sha256": sha, "sources": sources}


def pypi_wheel(filename: str, locks: dict[str, tuple[str, str]]) -> dict:
    dist, version = parse_wheel(filename)
    key = dist.lower().replace("_", "-")
    if key not in locks:
        raise RuntimeError(f"Lockfile has no project for {filename}")
    project, locked = locks[key]
    if locked != version:
        raise RuntimeError(f"Wheel version differs from lockfile: {filename}")
    data = fetch_json([
        f"https://pypi.tuna.tsinghua.edu.cn/pypi/{project}/{version}/json",
        f"https://pypi.org/pypi/{project}/{version}/json",
    ])
    for item in data["urls"]:
        if item["filename"] == filename:
            hosted = item["url"]
            tuna = hosted.replace("https://files.pythonhosted.org/", "https://pypi.tuna.tsinghua.edu.cn/")
            return {
                "bytes": item["size"],
                "sha256": item["digests"]["sha256"],
                "sources": [
                    {"url": tuna, "kind": "mirror"},
                    {"url": hosted, "kind": "official"},
                ],
            }
    raise RuntimeError(f"PyPI has no {filename}")


def model_member(path: str) -> dict:
    folder = "breeze-tts-2" if "/" not in path else "breeze-tts-2/" + path.rsplit("/", 1)[0]
    file_name = path.rsplit("/", 1)[-1]
    if path in MODEL_LFS:
        size, sha = MODEL_LFS[path]
    else:
        url = f"https://huggingface.co/BreezeBlue/Breeze-TTS-2/resolve/{REVISION}/{path}"
        payload = fetch_bytes(url)
        size, sha = len(payload), hashlib.sha256(payload).hexdigest()
    sources = [
        {
            "url": f"https://www.modelscope.cn/models/BreezeBlue/Breeze-TTS-2/resolve/master/{path}",
            "kind": "mirror",
        },
        {
            "url": f"https://huggingface.co/BreezeBlue/Breeze-TTS-2/resolve/{REVISION}/{path}",
            "kind": "official",
        },
    ]
    return {
        "path": path,
        "folder": folder,
        "fileName": file_name,
        "resourceId": f"{folder}/{file_name}",
        "bytes": size,
        "sha256": sha,
        "sources": sources,
    }


def main() -> None:
    provisioning = read(SOURCE / "provisioning.json")
    deps = next(item for item in provisioning["artifacts"] if item["id"] == "dependencies")
    locks = lock_map()
    wheels = []
    for filename in deps["requiredFiles"]:
        meta = pytorch_wheel(filename) if filename.startswith(("torch-", "torchaudio-")) else pypi_wheel(filename, locks)
        folder = "breeze-deps-cp312-cu128"
        wheels.append({
            "path": filename,
            "folder": folder,
            "fileName": filename,
            "resourceId": f"{folder}/{filename}",
            "bytes": meta["bytes"],
            "sha256": meta["sha256"],
            "sources": meta["sources"],
        })
        print(f"wheel {filename} {meta['bytes']} {meta['sha256'][:12]}", flush=True)
    models = [model_member(path) for path in MODEL_FILES]
    for item in models:
        print(f"model {item['path']} {item['bytes']} {item['sha256'][:12]}", flush=True)
    files_manifest = {
        "schemaVersion": 1,
        "pluginId": provisioning["pluginId"],
        "pluginVersion": provisioning["pluginVersion"],
        "resourceVersion": provisioning["version"],
        "pythonAbi": "cp312",
        "platform": "windows-x64",
        "cuda": "cu128",
        "modelRepo": "BreezeBlue/Breeze-TTS-2",
        "modelRevision": REVISION,
        "artifacts": [
            {
                "id": "dependencies",
                "target": deps["target"],
                "files": [{k: row[k] for k in ("path", "resourceId", "bytes", "sha256")} for row in wheels],
            },
            {
                "id": "model",
                "target": next(item["target"] for item in provisioning["artifacts"] if item["id"] == "model"),
                "files": [{k: row[k] for k in ("path", "resourceId", "bytes", "sha256")} for row in models],
            },
        ],
    }
    write(SOURCE / "install-files.json", files_manifest)
    seed_resources = []
    for row in wheels + models:
        seed_resources.append({
            "resourceId": row["resourceId"],
            "kind": "model-file",
            "entryRevision": 1,
            "folder": row["folder"],
            "fileName": row["fileName"],
            "bytes": row["bytes"],
            "sha256": row["sha256"],
            "sources": row["sources"],
            "manualPages": [],
            "gaps": [],
        })
    write(SOURCE / "install-files.seed-resources.json", seed_resources)
    print(json.dumps({
        "wheels": len(wheels),
        "models": len(models),
        "wheelBytes": sum(row["bytes"] for row in wheels),
        "modelBytes": sum(row["bytes"] for row in models),
    }))


if __name__ == "__main__":
    main()
