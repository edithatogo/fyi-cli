"""Verify development CI pins and asserts the selected repo-local Python runtime."""

from __future__ import annotations

import shlex
from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[1]
WORKFLOWS = (
    "ci.yml",
    "python-security-fuzzing.yml",
    "python315-compatibility.yml",
    "test-profile-isolation.yml",
    "profiling.yml",
    "mutation.yml",
    "frontier-conductor.yml",
    "external-registry-monitor.yml",
    "distribution-freshness.yml",
    "ci-learning-candidates.yml",
    "container-verification.yml",
    "project-sync.yml",
    "release.yml",
)


def test_repo_python_pin_is_exact() -> None:
    assert (ROOT / ".python-version").read_text(encoding="utf-8").strip() == "3.15.2"


def test_all_active_python_workflows_verify_repo_local_runtime() -> None:
    for name in WORKFLOWS:
        text = (ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")
        assert "3.15.2" in text, name
        assert "scripts/verify_python315_runtime.py" in text, name
        assert 'python-version: "3.11"' not in text, name
        assert 'python-version: "3.12"' not in text, name
        assert 'python-version: "3.15"' not in text, name


@pytest.mark.parametrize(
    "name",
    (
        "ci-learning-candidates.yml",
        "container-verification.yml",
        "distribution-freshness.yml",
        "project-sync.yml",
        "release.yml",
    ),
)
def test_direct_venv_workflows_select_the_verified_runtime(name: str) -> None:
    """A stale step label cannot qualify the interpreter used to build .venv."""
    expected = (ROOT / ".python-version").read_text(encoding="utf-8").strip()
    workflow = yaml.load(
        (ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8"),
        Loader=yaml.BaseLoader,
    )
    verified = 0
    for job in workflow["jobs"].values():
        selected = None
        for step in job["steps"]:
            if step.get("uses", "").startswith("actions/setup-python@"):
                selected = step.get("with", {}).get("python-version")
            if step.get("name") == "Verify repository-local Python environment":
                commands = [shlex.split(line, comments=True) for line in step["run"].splitlines()]
                create = ["python", "-m", "venv", ".venv"]
                verify = [".venv/bin/python", "scripts/verify_python315_runtime.py"]
                assert create in commands and verify in commands, name
                assert commands.index(create) < commands.index(verify), name
                assert selected == expected, (name, selected, expected)
                verified += 1
    assert verified == 1, name


def test_runtime_verifier_is_fail_closed_and_virtualenv_scoped() -> None:
    text = (ROOT / "scripts" / "verify_python315_runtime.py").read_text(encoding="utf-8")
    assert "REQUIRED_VERSION = (3, 15, 2)" in text
    assert "sys.prefix == sys.base_prefix" in text
    assert 'repository / ".venv"' in text


def test_mcp_compatibility_client_uses_the_same_python_pin() -> None:
    workflow = (ROOT / ".github/workflows/mcp-compatibility.yml").read_text(encoding="utf-8")
    assert 'python-version: "3.15.2"' in workflow
    assert "uv venv --python 3.15.2 .venv-mcp-client" in workflow
    assert "sys.version_info[:3] == (3, 15, 2) and sys.prefix != sys.base_prefix" in workflow
