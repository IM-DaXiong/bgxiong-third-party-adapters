"""Prepare a training dataset with tracked source bytes and explicit labels."""

import hashlib
import json
from pathlib import Path
from contextlib import contextmanager

from acestep.training.dataset_builder import DatasetBuilder as OfficialDatasetBuilder
from acestep.training.path_safety import get_safe_root, set_safe_root


@contextmanager
def training_path_root(directory: Path):
    previous = get_safe_root()
    set_safe_root(str(directory.resolve(strict=True)))
    try:
        yield
    finally:
        set_safe_root(previous)


class DatasetBuilder(OfficialDatasetBuilder):
    def scan_directory(self, directory: str):
        source = Path(directory).resolve(strict=True)
        with training_path_root(source):
            return super().scan_directory(str(source))


def source_identity(path: Path) -> dict:
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return {"byteLength": path.stat().st_size, "sha256": digest}


def save_dataset(input_dir: Path, destination: Path, labels: dict, name: str) -> Path:
    source = input_dir.resolve(strict=True)
    target = destination.resolve()
    if target.is_relative_to(source):
        raise ValueError("Dataset files must be saved outside the source audio directory")
    builder = DatasetBuilder()
    samples, _ = builder.scan_directory(str(source))
    if not samples:
        raise ValueError("No supported audio in the selected directory")
    selected = []
    fingerprints = {}
    known_labels = {"caption", "lyrics", "bpm", "keyscale", "timesignature", "language", "is_instrumental"}
    for index, sample in enumerate(samples):
        path = Path(sample.audio_path).resolve(strict=True)
        if not path.is_relative_to(source):
            raise ValueError(f"Audio path escapes the selected directory: {sample.filename}")
        relative = path.relative_to(source).as_posix()
        fields = labels.get(relative)
        if fields is None:
            continue
        if not isinstance(fields, dict) or set(fields) - known_labels or not fields.get("caption"):
            raise ValueError(f"Invalid training labels: {relative}")
        updated, _ = builder.update_sample(index, **fields, labeled=True)
        selected.append(updated)
        fingerprints[relative] = source_identity(path)
    if set(labels) != set(fingerprints) or not selected:
        raise ValueError("Every label must refer to a selected audio file")
    target.mkdir(parents=True, exist_ok=False)
    builder.samples = selected
    dataset = target / "dataset.json"
    with training_path_root(target):
        status = builder.save_dataset(str(dataset), name)
    if not dataset.is_file():
        raise ValueError(status)
    (target / "source-files.json").write_text(
        json.dumps({"root": str(source), "files": fingerprints}, indent=2) + "\n", encoding="utf8",
    )
    return dataset


def load_verified_dataset(path: Path) -> DatasetBuilder:
    receipt = json.loads(path.with_name("source-files.json").read_bytes())
    source = Path(receipt["root"]).resolve(strict=True)
    builder = DatasetBuilder()
    with training_path_root(path.parent):
        samples, status = builder.load_dataset(str(path))
    if not samples:
        raise ValueError(status)
    missing = set(receipt["files"])
    for sample in samples:
        audio = Path(sample.audio_path).resolve(strict=True)
        if not audio.is_relative_to(source):
            raise ValueError(f"Training source escapes dataset: {sample.filename}")
        relative = audio.relative_to(source).as_posix()
        if relative not in missing or receipt["files"][relative] != source_identity(audio):
            raise ValueError(f"Training source changed: {sample.filename}")
        missing.remove(relative)
    if missing:
        raise ValueError("Dataset is missing verified source files")
    return builder
