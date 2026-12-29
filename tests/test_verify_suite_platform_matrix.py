import importlib.util
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
MODULE_PATH = ROOT / "scripts/ci/verify-suite-platform-matrix.py"
SPEC = importlib.util.spec_from_file_location("suite_platform_matrix", MODULE_PATH)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
sys.path.insert(0, str(MODULE_PATH.parent))
SPEC.loader.exec_module(MODULE)
sys.path.pop(0)


COMMIT_A = "a" * 40
COMMIT_R = "b" * 40
COMMIT_H = "c" * 40


def manifest():
    return {
        "schema_version": 1,
        "matrix_id": "fortemi.suite-conformance.test-v1",
        "issue": "Fortemi/fortemi#1095",
        "authority": {
            "repository": "Fortemi/fortemi",
            "schema_commit": COMMIT_A,
            "runtime_commit": "9" * 40,
            "contract_path": "contracts/knowledge-shard/2.0.0/contract.json",
            "contract_sha256": "1" * 64,
            "contract_revision": "21",
            "server_compatibility_revision": "2026-07-06",
            "schema_bundle_sha256": "2" * 64,
            "profile": "2.0.0/full-v1",
        },
        "participants": {
            "fortemi_react": {
                "repository": "Fortemi/fortemi-react",
                "commit": COMMIT_R,
                "package": "@fortemi/core",
                "package_version": "2026.7.14",
                "package_tarball_sha256": "8" * 64,
                "package_tar_sha256": "a" * 64,
                "profile": "2.0.0/full-v1",
            },
            "hotm": {
                "repository": "Fortemi/HotM",
                "commit": COMMIT_H,
                "profile": "2.0.0/full-v1",
                "sidecar_release": "sidecar-test",
                "sidecar_assets": {
                    "linux-x86_64": "6" * 64,
                    "linux-arm64": "8" * 64,
                    "macos-arm64": "7" * 64,
                },
            },
        },
        "required_platforms": [
            {
                "id": "linux-x86_64",
                "os": "linux",
                "architecture": "x86_64",
                "runner": "matric-builder",
            },
            {
                "id": "linux-arm64",
                "os": "linux",
                "architecture": "arm64",
                "runner": "mutsu-colima",
            },
            {
                "id": "macos-arm64",
                "os": "macos",
                "architecture": "arm64",
                "runner": "mutsu",
            },
        ],
        "required_gates": list(MODULE.REQUIRED_GATES),
        "deferred_platforms": ["windows"],
        "claim_boundary": {
            "supported_platforms_only": True,
            "universal_portability": False,
            "complete_backup": False,
            "one_universal_schema": False,
            "launched_gui": False,
        },
    }


def platform_receipt(platform_id):
    os_name, arch = {
        "linux-x86_64": ("linux", "x86_64"),
        "linux-arm64": ("linux", "arm64"),
        "macos-arm64": ("macos", "arm64"),
    }[platform_id]
    return {
        "schema_version": 2,
        "source_sha": MODULE.git_value(ROOT, "rev-parse", "HEAD"),
        "matrix_id": "fortemi.suite-conformance.test-v1",
        "issue": "Fortemi/fortemi#1095",
        "status": "passed",
        "platform": {
            "id": platform_id,
            "os": os_name,
            "architecture": arch,
            "filesystem": "testfs",
        },
        "identity": {
            "authority_schema": COMMIT_A,
            "authority_runtime": "9" * 40,
            "fortemi_react": COMMIT_R,
            "fortemi_react_package_tar": "a" * 64,
            "hotm": COMMIT_H,
        },
        "required_gates": {
            gate: True for gate in MODULE.REQUIRED_GATES
        },
        "child_receipts": {
            "authority": "d" * 64,
            "fortemi_react": "e" * 64,
            "hotm": "f" * 64,
        },
        "claims": manifest()["claim_boundary"],
    }


def authority_receipt(platform_id):
    os_name, arch = {
        "linux-x86_64": ("linux", "x86_64"),
        "linux-arm64": ("linux", "arm64"),
        "macos-arm64": ("macos", "arm64"),
    }[platform_id]
    return {
        "schema_version": 1,
        "issue": "Fortemi/fortemi#1095",
        "status": "passed",
        "platform": {
            "id": platform_id,
            "os": os_name,
            "architecture": arch,
            "filesystem": "testfs",
        },
        "database": {
            "engine": "PostgreSQL",
            "provisioning": {
                "linux-x86_64": "managed-docker",
                "linux-arm64": "managed-docker",
                "macos-arm64": "managed-native",
            }[platform_id],
            "architecture": arch,
            "version": "18.0",
            "extensions": ["plpgsql", "postgis", "vector"],
        },
        "identity": {
            "schema_commit": COMMIT_A,
            "runtime_commit": "9" * 40,
            "contract_sha256": "1" * 64,
            "contract_revision": "21",
            "schema_bundle_sha256": "2" * 64,
            "openapi_sha256": "3" * 64,
            "asyncapi_sha256": "4" * 64,
        },
        "required_gates": {
            gate: True
            for gate in MODULE.REQUIRED_GATES
            if gate.startswith("authority.")
        },
        "claims": manifest()["claim_boundary"],
    }


def write_platform_bundle(root, platform_id, name=None):
    directory = root / (name or platform_id)
    directory.mkdir()
    receipt = platform_receipt(platform_id)
    for child, filename in {
        "authority": "authority-receipt.json",
        "fortemi_react": "react-receipt.json",
        "hotm": "hotm-receipt.json",
    }.items():
        child_path = directory / filename
        factory = {"authority": authority_receipt, "fortemi_react": react_receipt, "hotm": hotm_receipt}
        child_path.write_text(json.dumps(factory[child](platform_id)))
        receipt["child_receipts"][child] = hashlib.sha256(
            child_path.read_bytes()
        ).hexdigest()
    receipt_path = directory / "platform-receipt.json"
    receipt_path.write_text(json.dumps(receipt))
    return receipt_path


def react_receipt(platform_id):
    return {
        "schemaVersion": "fortemi.platform-contract-receipt.v1",
        "status": "passed",
        "repository": {"commit": COMMIT_R},
        "package": {"name": "@fortemi/core", "version": "2026.7.14"},
        "platform": {
            "id": {
                "linux-x86_64": "linux/x86_64",
                "linux-arm64": "linux/arm64",
                "macos-arm64": "darwin/arm64",
            }[platform_id]
        },
        "authority": [
            {
                "schemaVersion": "2.0.0",
                "commit": COMMIT_A,
                "contractRevision": "21",
                "contractSha256": "1" * 64,
                "schemaBundleSha256": "2" * 64,
            }
        ],
        "liveServer": {
            "status": "passed",
            "server": {
                "compatibility": {
                    "contractRevision": "2026-07-06",
                    "authRequired": True,
                }
            },
            "claims": {
                "liveServerToCore": True,
                "cleanDestination": True,
                "zeroMutationOnRejection": True,
            },
        },
        "claims": {
            "suiteWide": False,
            "completeBackup": False,
            "universalPlatformPortability": False,
        },
    }


def hotm_receipt(platform_id):
    os_name, arch, target, desktop_target = {
        "linux-x86_64": (
            "linux",
            "x86_64",
            "x86_64-unknown-linux-gnu",
            "tauri-command-core-linux-x86_64",
        ),
        "linux-arm64": (
            "linux",
            "arm64",
            "aarch64-unknown-linux-gnu",
            "tauri-command-core-linux-arm64",
        ),
        "macos-arm64": (
            "darwin",
            "arm64",
            "aarch64-apple-darwin",
            "tauri-command-core-darwin-arm64",
        ),
    }[platform_id]
    return {
        "schemaVersion": "hotm.live-asset-ci-receipt.v1",
        "issue": "Fortemi/HotM#284",
        "status": "passed",
        "profile": "2.0.0/full-v1",
        "identity": {
            "hotmCommit": COMMIT_H,
            "hotmWorktreeDirty": False,
            "fortemiCommit": "9" * 40,
            "fortemiHealthCommit": "9" * 40,
            "sidecarRelease": "sidecar-test",
            "sidecarSha256": {
                "linux-x86_64": "6" * 64,
                "linux-arm64": "8" * 64,
                "macos-arm64": "7" * 64,
            }[platform_id],
            "fixture": MODULE.HOTM_FIXTURE_IDENTITY,
        },
        "execution": {
            "os": os_name,
            "arch": arch,
            "target": target,
            "desktopTarget": desktop_target,
            "headless": True,
            "authenticationRequired": True,
            "storageBackend": "filesystem",
            "browserTarget": "playwright-chromium",
        },
        "children": {
            "browser": {"status": "passed", "sha256": "3" * 64},
            "tauri": {"status": "passed", "sha256": "4" * 64},
            "authorityContracts": {"status": "passed", "sha256": "5" * 64},
        },
        "claims": {
            **{claim: True for claim in MODULE.HOTM_REQUIRED_TRUE_CLAIMS},
            "launchedDesktopGui": False,
            "interactiveNativeDialogs": False,
            "suiteWidePortability": False,
        },
    }


class SuitePlatformMatrixTests(unittest.TestCase):
    def test_workflow_reads_downloaded_artifact_roots_exactly(self):
        workflow = (
            ROOT / ".gitea/workflows/suite-platform-contract.yml"
        ).read_text(encoding="utf-8")
        self.assertIn(
            'linux_artifact="suite-platform-artifacts/'
            'suite-platform-linux-x86_64"',
            workflow,
        )
        self.assertIn(
            'linux_arm_artifact="suite-platform-artifacts/'
            'suite-platform-linux-arm64"',
            workflow,
        )
        self.assertIn(
            'macos_artifact="suite-platform-artifacts/'
            'suite-platform-macos-arm64"',
            workflow,
        )
        self.assertIn("find_exact_file() {", workflow)
        self.assertIn("--artifact-root suite-platform-artifacts", workflow)
        self.assertNotIn(
            "*/linux-x86_64/platform-receipt.json",
            workflow,
        )

    def test_runner_defines_portable_package_digest_helper(self):
        runner = (
            ROOT / "scripts/ci/run-suite-platform-contract.sh"
        ).read_text(encoding="utf-8")
        self.assertIn("sha256_file() {", runner)
        self.assertIn('hashlib.file_digest(handle, "sha256")', runner)
        self.assertIn("sha256_gzip_payload() {", runner)
        self.assertIn('with gzip.open(sys.argv[1], "rb") as handle:', runner)
        self.assertIn("participants.fortemi_react.package_tar_sha256", runner)

    def test_runner_uses_portable_package_and_git_dependency_tools(self):
        runner = (
            ROOT / "scripts/ci/run-suite-platform-contract.sh"
        ).read_text(encoding="utf-8")
        self.assertIn("CARGO_NET_GIT_FETCH_WITH_CLI", runner)
        self.assertIn("pnpm_command=(pnpm)", runner)
        self.assertIn(
            'package_manager="$(node -p "require(\'./package.json\').packageManager")"',
            runner,
        )
        self.assertIn(
            '"pnpm@${pnpm_version}" >/dev/null',
            runner,
        )
        self.assertIn(
            'export PATH="${WORK_DIR}/pnpm-tools/node_modules/.bin:${PATH}"',
            runner,
        )
        self.assertNotIn("pnpm_command=(corepack pnpm)", runner)
        self.assertNotIn("corepack enable", runner)
        self.assertIn("npx playwright install chromium", runner)
        self.assertNotIn("--with-deps", runner)
        self.assertNotIn("apt-get", runner)

    def test_runner_serializes_shared_database_authority_tests(self):
        runner = (
            ROOT / "scripts/ci/run-suite-platform-contract.sh"
        ).read_text(encoding="utf-8")
        self.assertLess(runner.index("ulimit -c 0"), runner.index("ORCHESTRATOR_ROOT="))
        self.assertIn(
            "cargo test --workspace --exclude matric-jobs -- --test-threads=1",
            runner,
        )
        self.assertNotIn(
            "\n  cargo test --workspace --exclude matric-jobs\n",
            runner,
        )

    def run_authority_test_block(self, targets, fail_target=None):
        runner = (ROOT / "scripts/ci/run-suite-platform-contract.sh").read_text(
            encoding="utf-8"
        )
        block = runner.split("start_authority_server\nstop_authority_server\n\n", 1)[1]
        block = block.split('\npython3 "${ORCHESTRATOR_ROOT}', 1)[0]
        with tempfile.TemporaryDirectory() as directory:
            runtime = Path(directory)
            cargo = runtime / "cargo"
            cargo.write_text(
                f"#!{sys.executable}\n"
                "import json, os, pathlib, sys\n"
                "arguments = sys.argv[1:]\n"
                "targets = json.loads(os.environ['TEST_TARGETS'])\n"
                "selected = []\n"
                "if '--package' in arguments:\n"
                "    if '--lib' not in arguments or '--tests' not in arguments:\n"
                "        sys.exit(91)\n"
                "    if '--test' in arguments or '--test-threads=1' not in arguments:\n"
                "        sys.exit(92)\n"
                "    selected = ['lib', *targets]\n"
                "with open(os.environ['CARGO_LOG'], 'a') as log:\n"
                "    log.write(json.dumps({'arguments': arguments, 'targets': selected}) + '\\n')\n"
                "if os.environ.get('FAIL_TARGET') in selected:\n"
                "    sys.exit(101)\n",
                encoding="utf-8",
            )
            cargo.chmod(0o755)
            log = runtime / "cargo.jsonl"
            receipt = runtime / "authority-receipt.json"
            environment = {
                **os.environ,
                "PATH": f"{runtime}:{os.environ['PATH']}",
                "AUTHORITY_DIR": str(runtime),
                "TEST_TARGETS": json.dumps(targets),
                "CARGO_LOG": str(log),
                "FAIL_TARGET": fail_target or "",
            }
            result = subprocess.run(
                ["bash", "-c", f"set -euo pipefail\n{block}\nprintf passed > '{receipt}'"],
                env=environment,
                capture_output=True,
                text=True,
                timeout=10,
            )
            calls = [json.loads(line) for line in log.read_text().splitlines()]
            return result, calls, receipt.exists()

    def test_authority_test_invocation_discovers_historical_targets(self):
        targets = [
            "worker_integration_test",
            "schema_context_test",
            "schema_integration_test",
            "attachment_scan_handler_test",
        ]
        result, calls, receipt = self.run_authority_test_block(targets)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[0]["targets"], ["lib", *targets])
        self.assertEqual(len(calls), 4)
        self.assertTrue(receipt)

    def test_authority_test_invocation_retains_current_archive_isolation(self):
        targets = ["worker_integration_test", "archive_input_isolation_test"]
        result, calls, receipt = self.run_authority_test_block(targets)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("archive_input_isolation_test", calls[0]["targets"])
        self.assertTrue(receipt)

    def test_authority_test_failure_prevents_remaining_gates_and_receipt(self):
        targets = ["worker_integration_test", "archive_input_isolation_test"]
        result, calls, receipt = self.run_authority_test_block(
            targets, fail_target="archive_input_isolation_test"
        )
        self.assertEqual(result.returncode, 101)
        self.assertEqual(len(calls), 1)
        self.assertFalse(receipt)

    def test_runner_honors_pinned_asyncapi_fixture_capability(self):
        runner = (
            ROOT / "scripts/ci/run-suite-platform-contract.sh"
        ).read_text(encoding="utf-8")
        self.assertIn(
            "if [[ -e scripts/ci/asyncapi-event-fixtures.sh ]]",
            runner,
        )
        self.assertIn(
            "if [[ ! -x scripts/ci/asyncapi-event-fixtures.sh ]]",
            runner,
        )
        self.assertIn(
            "scripts/ci/asyncapi-event-fixtures.sh check",
            runner,
        )
        self.assertIn(
            "Pinned authority runtime ${AUTHORITY_RUNTIME_COMMIT}",
            runner,
        )

    def test_ci_builder_serializes_shared_database_tests(self):
        workflow = (
            ROOT / ".gitea/workflows/ci-builder.yaml"
        ).read_text(encoding="utf-8")
        self.assertIn(
            "cargo test --workspace --exclude matric-jobs -- --test-threads=1",
            workflow,
        )
        self.assertNotIn(
            "\n          cargo test --workspace --exclude matric-jobs\n",
            workflow,
        )

    def test_linux_arm64_uses_private_database_network_without_daemon_socket(self):
        workflow = (
            ROOT / ".gitea/workflows/suite-platform-contract.yml"
        ).read_text(encoding="utf-8")
        runner = (
            ROOT / "scripts/ci/run-suite-platform-contract.sh"
        ).read_text(encoding="utf-8")

        self.assertNotIn(
            "/var/run/docker.sock:/var/run/docker.sock",
            workflow,
        )
        self.assertIn(
            'scripts/ci/create-explicit-docker-network.sh', workflow
        )
        self.assertIn(
            "-e SUITE_PLATFORM_DATABASE_PROVISIONING=managed-docker",
            workflow,
        )
        self.assertIn(
            'if [[ -n "${SUITE_PLATFORM_MANAGED_DATABASE_URL:-}" ]]',
            runner,
        )
        self.assertIn(
            'dropdb --force --maintenance-db="$MANAGED_DATABASE_MAINTENANCE_URL"',
            runner,
        )

    def test_linux_arm64_remote_script_uses_passed_run_id(self):
        workflow = (
            ROOT / ".gitea/workflows/suite-platform-contract.yml"
        ).read_text(encoding="utf-8")
        remote_script = workflow.split("<<'REMOTE_SCRIPT'", 1)[1].split(
            "\n          REMOTE_SCRIPT", 1
        )[0]

        self.assertIn('run_id="$7"', remote_script)
        self.assertIn(
            '"$build_dir/scripts/ci/create-explicit-docker-network.sh"',
            remote_script,
        )
        self.assertIn('"$network" "$run_id"', remote_script)
        self.assertNotIn("${GITHUB_RUN_ID}", remote_script)
        self.assertIn('-e GITHUB_RUN_ID="$run_id"', remote_script)

    def test_accepts_exact_manifest_and_all_required_platforms(self):
        value = manifest()
        MODULE.validate_manifest(value)
        for platform_id in ("linux-x86_64", "linux-arm64", "macos-arm64"):
            self.assertEqual(
                MODULE.validate_platform_receipt(platform_receipt(platform_id), value)[0],
                platform_id,
            )

    def test_distinguishes_release_tarball_from_cross_platform_tar_payload(self):
        value = manifest()
        self.assertEqual(
            MODULE.manifest_participant_commits(value)[
                "fortemi_react_package_tar"
            ],
            "a" * 64,
        )
        del value["participants"]["fortemi_react"]["package_tar_sha256"]
        with self.assertRaises(MODULE.VerificationError):
            MODULE.validate_manifest(value)

    def test_accepts_bounded_authority_receipts(self):
        value = manifest()
        MODULE.validate_authority_receipt(
            authority_receipt("linux-x86_64"), value
        )
        MODULE.validate_authority_receipt(
            authority_receipt("linux-arm64"), value
        )
        MODULE.validate_authority_receipt(
            authority_receipt("macos-arm64"), value
        )

    def test_rejects_missing_or_broad_platform_claim(self):
        value = manifest()
        receipt = platform_receipt("linux-x86_64")
        receipt["claims"]["universal_portability"] = True
        with self.assertRaisesRegex(MODULE.VerificationError, "claim boundary drift"):
            MODULE.validate_platform_receipt(receipt, value)

    def test_rejects_manifest_that_omits_a_required_gate(self):
        value = manifest()
        value["required_gates"].remove("react-core.live-server")
        with self.assertRaisesRegex(MODULE.VerificationError, "exact suite gate set"):
            MODULE.validate_manifest(value)

    def test_rejects_participant_revision_drift(self):
        value = manifest()
        receipt = platform_receipt("macos-arm64")
        receipt["identity"]["hotm"] = "9" * 40
        with self.assertRaisesRegex(MODULE.VerificationError, "identity drift"):
            MODULE.validate_platform_receipt(receipt, value)

    def test_validates_child_receipt_platform_and_authority_bindings(self):
        value = manifest()
        for platform_id in ("linux-x86_64", "linux-arm64", "macos-arm64"):
            MODULE.validate_react_receipt(
                react_receipt(platform_id), value, platform_id
            )
            MODULE.validate_hotm_receipt(
                hotm_receipt(platform_id), value, platform_id
            )

        stale = react_receipt("linux-x86_64")
        stale["authority"][0]["contractRevision"] = "20"
        with self.assertRaisesRegex(MODULE.VerificationError, "authority binding"):
            MODULE.validate_react_receipt(stale, value, "linux-x86_64")

        stale_live = react_receipt("linux-x86_64")
        stale_live["liveServer"]["server"]["compatibility"]["contractRevision"] = "20"
        with self.assertRaisesRegex(MODULE.VerificationError, "live authority-to-core"):
            MODULE.validate_react_receipt(stale_live, value, "linux-x86_64")

        wrong_package = react_receipt("linux-x86_64")
        wrong_package["package"]["version"] = "2026.7.13"
        with self.assertRaisesRegex(MODULE.VerificationError, "package identity"):
            MODULE.validate_react_receipt(wrong_package, value, "linux-x86_64")

        wrong_authority = hotm_receipt("macos-arm64")
        wrong_authority["identity"]["fortemiCommit"] = "8" * 40
        with self.assertRaisesRegex(MODULE.VerificationError, "runtime drift"):
            MODULE.validate_hotm_receipt(wrong_authority, value, "macos-arm64")

        wrong_sidecar = hotm_receipt("macos-arm64")
        wrong_sidecar["identity"]["sidecarSha256"] = "6" * 64
        with self.assertRaisesRegex(MODULE.VerificationError, "sidecar asset drift"):
            MODULE.validate_hotm_receipt(wrong_sidecar, value, "macos-arm64")

    def test_aggregate_requires_all_distinct_platforms(self):
        value = manifest()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            linux = write_platform_bundle(root, "linux-x86_64", "linux")
            duplicate = write_platform_bundle(root, "linux-x86_64", "duplicate")
            macos = write_platform_bundle(root, "macos-arm64", "macos")
            output = root / "aggregate.json"
            with self.assertRaisesRegex(MODULE.VerificationError, "duplicate platform"):
                MODULE.aggregate_receipts([linux, duplicate, macos], value, output)

    def test_aggregate_writes_bounded_claim(self):
        value = manifest()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            linux = write_platform_bundle(root, "linux-x86_64")
            linux_arm = write_platform_bundle(root, "linux-arm64")
            macos = write_platform_bundle(root, "macos-arm64")
            output = root / "aggregate.json"
            MODULE.aggregate_receipts([linux, linux_arm, macos], value, output)
            aggregate = json.loads(output.read_text())
            self.assertEqual(aggregate["status"], "passed")
            self.assertFalse(aggregate["claims"]["universal_portability"])
            self.assertEqual(
                set(aggregate["platform_receipts"]),
                {"linux-x86_64", "linux-arm64", "macos-arm64"},
            )


if __name__ == "__main__":
    unittest.main()
