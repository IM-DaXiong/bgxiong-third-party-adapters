#!/usr/bin/env python3
"""Offline publisher syntax/environment regressions; no keys, signing, or network."""
import importlib.util
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

spec = importlib.util.spec_from_file_location('publisher', Path(__file__).with_name('publish-online-index.py'))
publisher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(publisher)


class PublisherContractTests(unittest.TestCase):
    def test_local_comfy_requires_service_or_node_binding(self):
        pack = __import__("pack-cdn-directory")
        row = {"pluginId": "example", "sourceManifest": "packages/workflow-adapters/example/manifest.json"}
        envelope = {"hostConfig": {"configuration": {"endpointBaseUrl": "http://127.0.0.1:8188"}}}
        with self.assertRaisesRegex(pack.PackError, "missing saved ComfyUI"):
            pack.check_comfy_binding(row, envelope)
        for binding in ({"serviceOnly": True}, {"customNodes": "comfy-nodes"}):
            pack.check_comfy_binding(row, dict(envelope, comfyui=binding))
        pack.check_comfy_binding(dict(row, sourceManifest="packages/cloud-adapters/example/manifest.json"), envelope)

    def test_suspension_only_removes_first_install_across_all_compatible_versions(self):
        rows = [
            dict(pluginId='a', version='1.0.4', newInstall=True, upgradeFrom=[]),
            dict(pluginId='a', version='1.0.6', newInstall=True, upgradeFrom=[{'version': '1.0.4'}]),
            dict(pluginId='b', version='1.0.1', newInstall=True, upgradeFrom=[]),
            dict(pluginId='c', version='1.0.2', newInstall=False, upgradeFrom=[]),
        ]
        expected = [dict(r, newInstall=False) if r['pluginId'] == 'a' else dict(r) for r in rows]
        self.assertEqual(publisher.apply_install_suspensions(rows, ['a']), expected)

    def test_older_host_compatibility_uses_exact_previously_published_zip(self):
        from online_compatibility import retained_files
        import hashlib
        with TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "release").mkdir()
            row = {"pluginId": "local.test", "version": "1.1.0",
                   "files": [{"path": "manifest.json", "sha256": hashlib.sha256(b"old").hexdigest()}]}
            path = root / "local.test-1.1.0.zip"
            with zipfile.ZipFile(path, "w") as zipped:
                zipped.writestr("manifest.json", b"old")
            data = path.read_bytes()
            (root / "release/cdn-published.json").write_text(json.dumps({"files": {path.name: {
                "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}}}))
            self.assertEqual(retained_files(root, row, (root,)), (path.name, [("manifest.json", b"old")]))
            path.write_bytes(data + b"changed")
            with self.assertRaisesRegex(ValueError, "digest mismatch"):
                retained_files(root, row, (root,))

    def test_managed_speech_uses_frozen_bytes_and_requires_exact_host_evidence(self):
        packer_spec = importlib.util.spec_from_file_location('packer', Path(__file__).with_name('pack-cdn-directory.py'))
        packer = importlib.util.module_from_spec(packer_spec)
        packer_spec.loader.exec_module(packer)
        with TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'release/evidence').mkdir(parents=True)
            current = root / 'artifacts/current/local.test.speech'
            source = current / '1.0.4'
            (source / 'adapter-pack').mkdir(parents=True)
            files = {
                'adapter-pack/manifest.json': json.dumps({'pluginId': 'local.test.speech', 'version': '1.0.4', 'displayName': 'Speech'}).encode(),
                'provisioning.json': json.dumps({'pluginId': 'local.test.speech', 'pluginVersion': '1.0.4', 'version': '1.0.3'}).encode(),
                'prepare-resources.ps1': b'fixture',
            }
            frozen = current / '1.0.4.zip'
            with zipfile.ZipFile(frozen, 'w') as archive:
                for path, data in files.items():
                    (source / path).write_bytes(data)
                    archive.writestr(path, data)
            lock = {'schemaVersion': 1, 'packages': [
                {'kind': 'speechManaged', 'pluginId': 'local.test.speech', 'version': '1.0.4',
                 'files': [{'path': path, 'source': (source / path).relative_to(root).as_posix(),
                            'sha256': publisher.digest(data)} for path, data in files.items()]}
            ]}
            (root / 'release/current.json').write_text(json.dumps(lock), encoding='utf-8')
            entry = dict(pluginId='local.test.speech', version='1.0.4', resourceVersion='1.0.3', newInstall=True,
                         upgradeFrom=[], hostVersionRange='>=0.6.1126', evidence='release/evidence/proof.json')
            (root / 'release/online-releases.json').write_text(json.dumps({'schemaVersion': 1, 'packages': [entry]}), encoding='utf-8')
            proof = dict(managedSpeechQualified=True, newInstallQualified=True, exitCode=0, pluginId='local.test.speech',
                         version='1.0.4', resourceVersion='1.0.3', hostVersion='0.6.1126',
                         targetZipBytes=frozen.stat().st_size, targetZipSha256=publisher.digest(frozen.read_bytes()))
            (root / entry['evidence']).write_text(json.dumps(proof), encoding='utf-8')
            candidate = root / 'candidate'
            candidate.mkdir()
            with (
                patch.multiple(packer, ROOT=root, DEST=root / 'current', QUALIFICATION=root / 'qualification'),
                patch.object(publisher, 'ROOT', root),
            ):
                packer.assemble(packer.locked_packages(), candidate)
                self.assertEqual((candidate / 'local.test.speech-1.0.4.zip').read_bytes(), frozen.read_bytes())
                packages = publisher.validated_packages(SimpleNamespace(source_lock=[]), candidate)
                self.assertEqual(packages[0]['dependencies'], [{'kind': 'sdkSpeech', 'resourceVersion': '1.0.3'}])
                proof['hostVersion'] = '0.6.1125'
                (root / entry['evidence']).write_text(json.dumps(proof), encoding='utf-8')
                with self.assertRaisesRegex(ValueError, 'exact host/resource qualification'):
                    publisher.validated_packages(SimpleNamespace(source_lock=[]), candidate)
                approval = dict(schemaVersion=1, kind='ownerAuthorizedWithoutFirstInstall',
                                authorization='Test exact production acceptance authorization',
                                packages=[{key: proof[key] for key in (
                                    'pluginId', 'version', 'resourceVersion', 'targetZipBytes', 'targetZipSha256'
                                )} | {'hostVersionRange': entry['hostVersionRange']}])
                (root / entry['evidence']).write_text(json.dumps(approval), encoding='utf-8')
                self.assertEqual(publisher.validated_packages(SimpleNamespace(source_lock=[]), candidate), packages)
                eligibility = root / 'release/online-releases.json'
                prior = publisher.validated_packages(SimpleNamespace(source_lock=[]), candidate)
                self.assertIs(prior[0]['newInstall'], True)
                for invalid in ('local.test.speech', ['typo'], [None], ['local.test.speech'] * 2):
                    eligibility.write_text(json.dumps(dict(schemaVersion=1, packages=[entry],
                                                           suspendNewInstall=invalid)), encoding='utf-8')
                    with self.assertRaisesRegex(ValueError, 'suspendNewInstall'):
                        publisher.validated_packages(SimpleNamespace(source_lock=[]), candidate)
                eligibility.write_text(json.dumps(dict(schemaVersion=1, packages=[entry],
                                                       suspendNewInstall=['local.test.speech'])), encoding='utf-8')
                self.assertEqual(publisher.validated_packages(SimpleNamespace(source_lock=[]), candidate),
                                 [dict(prior[0], newInstall=False)])
                # Suspension cannot make changed evidence valid.
                approval['packages'][0]['resourceVersion'] = '1.0.2'
                (root / entry['evidence']).write_text(json.dumps(approval), encoding='utf-8')
                with self.assertRaisesRegex(ValueError, 'does not cover this exact ZIP and host'):
                    publisher.validated_packages(SimpleNamespace(source_lock=[]), candidate)

    def test_owner_authorization_applies_to_exact_zip_and_host_only(self):
        entry = dict(pluginId='example', version='1.0.0', hostVersionRange='=0.6.1119',
                     upgradeFrom=[])
        digest = 'a' * 64
        approval = dict(schemaVersion=1, kind='ownerAuthorizedWithoutFirstInstall',
                        authorization='Unique current batch',
                        packages=[dict(pluginId='example', version='1.0.0',
                                       hostVersionRange='=0.6.1119', targetZipBytes=1024,
                                       targetZipSha256=digest)])
        publisher.validate_first_install(entry, approval, 1024, digest)
        for invalid_entry, size, sha in [
            (dict(entry, hostVersionRange='*'), 1024, digest),
            (dict(entry, version='1.0.1'), 1024, digest),
            (dict(entry, upgradeFrom=[{'version': '0.9.0'}]), 1024, digest),
            (entry, 1025, digest),
            (entry, 1024, 'b' * 64),
        ]:
            with self.subTest(entry=invalid_entry, size=size, digest=sha):
                with self.assertRaisesRegex(ValueError, 'does not cover this exact ZIP and host'):
                    publisher.validate_first_install(invalid_entry, approval, size, sha)

    def test_owner_authorized_online_batch_pins_source_and_target(self):
        entry = dict(pluginId='example', version='1.0.4', hostVersionRange='>=0.6.1130',
                     newInstall=True, upgradeFrom=[dict(version='1.0.3', manifestSha256='a' * 64)])
        target = dict(entry, targetZipBytes=1024, targetZipSha256='b' * 64)
        approval = dict(schemaVersion=1, kind='ownerAuthorizedBeforeOnlineAcceptance',
                        authorization='Authorize this exact batch before acceptance',
                        packages=[target], sourceLock='release/evidence/source.json')
        publisher.validate_owner_authorized_online_batch(entry, approval, 1024, 'b' * 64)
        for invalid, size, sha in [
            (dict(entry, newInstall=False), 1024, 'b' * 64),
            (dict(entry, hostVersionRange='>=0.6.1129'), 1024, 'b' * 64),
            (dict(entry, upgradeFrom=[dict(version='1.0.3', manifestSha256='f' * 64)]), 1024, 'b' * 64),
            (entry, 1023, 'b' * 64),
            (entry, 1024, 'c' * 64),
        ]:
            with self.subTest(entry=invalid, size=size, sha=sha), self.assertRaises(ValueError):
                publisher.validate_owner_authorized_online_batch(invalid, approval, size, sha)

    def test_upgrade_requires_one_successful_run_for_each_exact_source(self):
        entry = {
            'pluginId': 'test.adapter', 'version': '2.0.0', 'hostVersionRange': '>=0.6.1129',
            'upgradeFrom': [{'version': '1.0.0', 'manifestSha256': 'a' * 64},
                            {'version': '1.0.1', 'manifestSha256': 'b' * 64}],
        }
        target = 'c' * 64
        base = dict(kind='installedSourceOnlineUpgrade', pluginId=entry['pluginId'],
                    targetVersion=entry['version'], targetZipBytes=1024, targetZipSha256=target,
                    hostVersion='0.6.1129', hostExeSha256='d' * 64, testBinarySha256='f' * 64,
                    evidenceSha256='e' * 64,
                    validatedHostRange=entry['hostVersionRange'], phase='done', currentSelectionMigrated=True)
        runs = [dict(base, sourceVersion=src['version'], sourceManifestSha256=src['manifestSha256'])
                for src in entry['upgradeFrom']]
        with self.assertRaisesRegex(ValueError, 'Missing installed-source'):
            publisher.validate_installed_upgrades(entry, {'newInstallQualified': True}, 1024, target)
        publisher.validate_installed_upgrades(entry, {'installedUpgradeRuns': runs}, 1024, target)
        for change in ({'phase': 'failed'}, {'currentSelectionMigrated': False},
                       {'sourceManifestSha256': 'f' * 64}, {'targetZipSha256': 'f' * 64}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                publisher.validate_installed_upgrades(
                    entry, {'installedUpgradeRuns': [runs[0], dict(runs[1], **change)]}, 1024, target)

    def test_valid_host_ranges(self):
        for value in ['*', 'x', 'X', '^0.6', '>=0.6.0', '>= 0.6.0, <1.0.0',
                      '1', '1.2', '~1.2.3', '1.2.*', '1.x.*', '=1.2.3',
                      '<1.2.3-alpha.1+build.01', ' 1.2.3 ', '>1.*', '1.2.X']:
            with self.subTest(value=value):
                self.assertTrue(publisher.valid_host_range(value))

    def test_invalid_host_ranges(self):
        for value in ['', ' ', 'nonsense', '1.2.3 || 2', '1.2.3 - 2.0.0',
                      '>=1.0.0 <2.0.0', '01.2.3', '1.02', '1.2.03', '1.x.3',
                      '1.2.3-', '1.2.3+..', '1.2.3-alpha.01', '1.2-alpha',
                      '* , >=1', '>=*', '==1.2.3', '1.2.3,', '\t1.2.3',
                      '1.2.3\n', '18446744073709551616.0.0', None, 1]:
            with self.subTest(value=value):
                self.assertFalse(publisher.valid_host_range(value))

    def test_comparator_limit(self):
        self.assertTrue(publisher.valid_host_range(','.join(['>=1'] * 32)))
        self.assertFalse(publisher.valid_host_range(','.join(['>=1'] * 33)))

    def test_valid_stable_versions_and_build_metadata(self):
        for value in ['0.0.0', '1.2.3', '1.2.3+build.01', '18446744073709551615.0.0']:
            with self.subTest(value=value):
                self.assertTrue(publisher.stable_version(value))

    def test_rejects_prerelease_overflow_and_empty_build_identifiers(self):
        for value in ['1.2.3-alpha', '01.2.3', '1.2.3+.', '1.2.3+build..id',
                      '18446744073709551616.0.0', '1.2.3+id.', '1.2', None, 1]:
            with self.subTest(value=value):
                self.assertFalse(publisher.stable_version(value))

    def test_signer_never_inherits_application_signing_identity(self):
        env = publisher.signer_environment('index-test-sentinel', {
            'PATH': 'retained-test-path',
            'TAURI_SIGNING_PRIVATE_KEY': 'application-test-sentinel',
            'TAURI_SIGNING_PRIVATE_KEY_PASSWORD': 'application-password-test-sentinel',
            'BGX_ADAPTER_INDEX_KEY_PASSWORD': 'source-password-test-sentinel',
        })
        self.assertEqual(env, {'PATH': 'retained-test-path',
                              'TAURI_SIGNING_PRIVATE_KEY_PASSWORD': 'index-test-sentinel'})

    def test_online_and_prepared_indexes_determine_next_sequence(self):
        old = {'file': 'old-1.0.0.zip', 'sha256': 'a' * 64}
        new = {'file': 'new-1.0.0.zip', 'sha256': 'b' * 64}
        receipt = {'sequence': 2, 'payloadSha256': 'original'}

        def verified(raw, _public):
            return {
                b'public': ({'sequence': 4, 'packages': [old]}, 'published'),
                b'candidate': ({'sequence': 5, 'packages': [old, new]}, 'candidate'),
            }[raw]

        with TemporaryDirectory() as directory, \
                patch.object(publisher, 'public_index_bytes', return_value=b'public'), \
                patch.object(publisher, 'verified_index', side_effect=verified):
            latest = Path(directory) / 'latest.json'
            self.assertEqual(publisher.prepare_index([old], receipt, '', latest), (b'public', 4))
            self.assertEqual(publisher.prepare_index([old, new], receipt, '', latest), (None, 5))
            latest.write_bytes(b'candidate')
            self.assertEqual(publisher.prepare_index([old, new], receipt, '', latest), (b'candidate', 5))
            self.assertEqual(publisher.prepare_index([old], receipt, '', latest), (None, 6))
            with self.assertRaisesRegex(ValueError, 'change published ZIP'):
                publisher.prepare_index([dict(old, sha256='c' * 64)], receipt, '', latest)
            with self.assertRaisesRegex(ValueError, 'publication receipt'):
                publisher.prepare_index([old], dict(receipt, sequence=5), '', latest)


    def test_local_signing_checks_receipt_without_network_and_reuses_signed_payload(self):
        package = {'file': 'example-1.0.0.zip', 'sha256': 'a' * 64}
        receipt = {'sequence': 10, 'payloadSha256': 'verified'}
        with TemporaryDirectory() as directory, \
                patch.object(publisher, 'public_index_bytes', side_effect=AssertionError('network')), \
                patch.object(publisher, 'verified_index', return_value=(
                    {'sequence': 10, 'packages': [package]}, 'verified')):
            latest = Path(directory) / 'latest.json'
            latest.write_bytes(b'signed')
            self.assertEqual(publisher.prepare_local_index([package], receipt, '', latest), (b'signed', 10))
            self.assertEqual(publisher.prepare_local_index([], receipt, '', latest), (None, 11))
            with self.assertRaisesRegex(ValueError, 'publication receipt'):
                publisher.prepare_local_index([], dict(receipt, payloadSha256='other'), '', latest)
            with self.assertRaisesRegex(ValueError, 'change signed ZIP'):
                publisher.prepare_local_index([dict(package, sha256='b' * 64)], receipt, '', latest)


class UploadDirectoryTests(unittest.TestCase):
    def test_only_current_signed_batch_replaces_upload_directory(self):
        packer = importlib.import_module('pack-cdn-directory')
        verifier = importlib.import_module('stage-cdn-upload-directory')
        name = 'example-1.0.0.zip'
        locked = [(name, [('adapter-install.json', b'{}')])]
        with TemporaryDirectory() as directory:
            root = Path(directory)
            cdn = root / 'artifacts/cdn'
            workspace = root / 'artifacts/cdn-index'
            qualification = workspace / 'qualification'
            cdn.mkdir(parents=True)
            (cdn / 'previous.zip').write_bytes(b'previous upload')
            (cdn / 'latest.json').write_bytes(b'previous signature')
            release = root / 'release'
            release.mkdir()
            (release / 'online-index-receipt.json').write_text(
                json.dumps({'sequence': 1, 'payloadSha256': 'previous'}), encoding='utf-8')
            with patch.multiple(packer, ROOT=root, DEST=cdn, QUALIFICATION=qualification), \
                    patch.multiple(verifier, ROOT=root, INDEX_DIR=workspace):
                with self.assertRaisesRegex(packer.PackError, 'Missing production-signed latest.json'):
                    packer.publish(locked, local_only=True)
                packer.publish(locked, qualification=True)
                data = (qualification / name).read_bytes()
                expected = {'pluginId': 'example', 'version': '1.0.0', 'newInstall': True,
                            'file': name, 'bytes': len(data), 'sha256': packer.sha256(data)}

                def index(raw, _public):
                    package = dict(expected, newInstall=raw == b'current')
                    return {'sequence': 2, 'packages': [package]}, 'signed'

                publisher_fixture = SimpleNamespace(
                    KEY_ID='test', verified_index=index,
                    validated_packages=lambda _args, _staging: [expected])
                with patch.object(verifier, 'load_publisher', return_value=publisher_fixture), \
                        patch.object(verifier, 'host_public_trust', return_value=('test', 'test-public')):
                    (workspace / 'latest.json').write_bytes(b'unqualified')
                    with self.assertRaisesRegex(verifier.StageError, 'current online qualification'):
                        packer.publish(locked, local_only=True)
                    self.assertEqual((cdn / 'latest.json').read_bytes(), b'previous signature')
                    self.assertTrue((cdn / 'previous.zip').exists())
                    (workspace / 'latest.json').write_bytes(b'current')
                    packer.publish(locked, local_only=True)
                self.assertEqual({p.name for p in cdn.iterdir()}, {name, 'SHA256SUMS.txt', 'latest.json'})
                self.assertEqual((cdn / name).read_bytes(), data)
                self.assertEqual((cdn / 'latest.json').read_bytes(), b'current')


if __name__ == '__main__':
    unittest.main()
