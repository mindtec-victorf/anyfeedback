"""Runs the tests of the queue of changes, `assets/send.js`, which need no browser."""
import pathlib
import shutil
import subprocess

import pytest


@pytest.mark.skipif(not shutil.which("node"), reason="node runs these tests")
def test_the_queue_of_changes():
    out = subprocess.run(["node", "--test", str(pathlib.Path(__file__).with_name("send.test.mjs"))], capture_output=True, text=True, encoding="utf-8", timeout=120)
    assert out.returncode == 0, out.stdout + out.stderr
