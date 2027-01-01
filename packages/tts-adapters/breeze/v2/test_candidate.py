"""Read-only acceptance checks. No application launch, installer or model download."""
import argparse
import ast
from pathlib import Path
import unittest

from build_candidate import PLUGIN, SOURCE, VERSION, capabilities, digest, read, server, source_artifacts
from offline import check_files, check_packages, pinned_packages


def routes(src):
    return {ast.unparse(decorator) for node in ast.parse(src).body
            if isinstance(node, (ast.AsyncFunctionDef, ast.FunctionDef))
            for decorator in node.decorator_list if ast.unparse(decorator).startswith("app.")}


class Parity(unittest.TestCase):
    def test_keeps_routes_and_removes_old_bootstrap(self):
        selected = server()
        original = (SOURCE / "companion/sidecar_server.py").read_text(encoding="utf8")
        self.assertEqual(routes(selected), routes(original))
        for retired in ("ensure_artifacts(", "bgx_remote_fetch", "start-sidecar", "load_manifest(",
                        "_resolve_shared_dir", "18200"):
            self.assertNotIn(retired, selected)
        self.assertIn('Jobs(STATE / "jobs-v1"',selected)
        self.assertIn('"instanceId": INSTANCE',selected)

    def test_v3_keeps_execution_semantics(self):
        previous=read(SOURCE/"adapter/src/capabilities.json")["capabilityContracts"][0]
        next_contract=capabilities()["capabilityContracts"][0]
        old, new=previous["operations"][0],next_contract["operations"][0]
        self.assertEqual((old["version"],new["version"]),(1,3))
        for key in ("mediaSlots","outputSlots","execution","id","uiSchema"):
            self.assertEqual(old[key],new[key])
        self.assertTrue(new["execution"]["resumable"])
        self.assertTrue(new["execution"]["remoteIdempotency"])
        self.assertEqual(new["execution"]["cancellation"],"remote")

    def test_reuse_identities(self):
        rows,_=source_artifacts()
        self.assertEqual({r["id"] for r in rows},{"python","wheelhouse","sox","checkpoints"})
        self.assertEqual(sum(int(r["byteLength"]) for r in rows),10843145792)
        self.assertEqual(len(pinned_packages(SOURCE/"companion/requirements.lock.txt")),92)


def check_candidate(out: Path):
    root=out/PLUGIN/VERSION
    pack=root/"adapter-pack"
    external=out/f"{PLUGIN}-{VERSION}.provisioning.json"
    doc=read(root/"provisioning.json")
    assert external.read_bytes()==(root/"provisioning.json").read_bytes()
    assert doc["schemaVersion"]==2 and doc["bundle"]==read(pack/"tts-bundle.json")
    model,=doc["bundle"]["models"]
    old=read(SOURCE/"tts-bundle.json")["models"][0]
    for key in ("modes","fields","references","languages","requirements","outputMimeTypes"):
        assert old["speech"][key]==model["speech"][key],key
    runtime,=doc["bundle"]["runtimes"]
    manifest=read(pack/"manifest.json")
    assert manifest["version"]==VERSION==capabilities()["pluginVersion"]==doc["bundle"]["version"]
    assert manifest["artifactSha256"]==doc["bundle"]["adapter"]["sha256"]==digest(pack/"adapter.wasm")
    assert manifest["requiredFeatures"]==["submission-resolution-v1"]
    assert runtime["code"]["sha256"]==digest(pack/"companion/files.json")
    assert "pythonAbi" not in runtime
    for item in read(pack/"companion/files.json")["files"]:
        src=pack/"companion"/item["path"]
        assert item["sha256"]==digest(src) and item["byteLength"]==str(src.stat().st_size)
        assert src.suffix.lower() not in (".ps1",".sh",".bat",".cmd",".pyc")
    for name in ("request_map.py","breeze_runtime.py","durable_jobs.py"):
        assert digest(pack/"companion"/name)==digest(SOURCE/"companion"/name)
    assert read(out/"candidate.json")["suspendNewInstall"] is True
    assert read(out/"candidate.json")["releaseEligible"] is False
    assert read(out/"package-check.json")["status"]=="VALIDATED"
    print("Candidate and package evidence match.")


def check_existing(root):
    """Check installed receipts and files as migration evidence, never executable authorization."""
    original=read(SOURCE/"provisioning.json")
    valid=0
    locations={"python":"python","model":"store/checkpoints","dependencies":"store/wheelhouse","sox":"runtime/sox"}
    for artifact in original["artifacts"]:
        name=artifact["id"]
        if name=="runtime":
            continue
        folder=root/locations[name]
        marker=read(folder/f".resource-{name}.json")
        assert marker["sha256"]==artifact["sha256"] and marker["version"]==original["version"]
        check_files(folder,artifact["requiredFiles"])
        valid+=1
    lock=SOURCE/"companion/requirements.lock.txt"
    check_packages(lock,root/"runtime/.venv/Lib/site-packages")
    print(f"Existing inventory: {valid} receipts, {len(pinned_packages(lock))} locked versions verified.")


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out",type=Path)
    parser.add_argument("--existing",type=Path)
    args=parser.parse_args()
    if args.out:
        check_candidate(args.out.resolve())
    if args.existing:
        check_existing(args.existing.resolve())
    unittest.main(argv=["test_candidate.py"])
