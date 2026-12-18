"""Exercise setup orchestration with no package, hardware or network access."""
import ctypes
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
from unittest.mock import patch


def check(mode):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        commands = []

        def fake_run(command, check):
            assert check
            commands.append(command)
            if mode == "fallback" and command[2] == "-c" and len(command) == 4:
                raise subprocess.CalledProcessError(1, command)
            if "fetch" in command:
                (root / "cache").mkdir()
                (root / "cache/model.onnx").write_bytes(b"test")
                for module in ["onnx_asr", "onnxruntime"]:
                    path = root / "venv/lib/python3.12/site-packages" / module
                    path.mkdir(parents=True)
                    (path / "__init__.py").write_text("# mock")

        class Driver:
            def cuInit(self, flags):
                return int(mode == "cpu")

            def cuDeviceGetCount(self, count):
                count._obj.value = 1
                return 0

        args = ["setup.py", tmp, str(root / "progress"), "adapter"]
        with patch.object(sys, "argv", args), patch.object(sys, "version_info", (3, 12)), \
                patch.object(ctypes, "CDLL", return_value=Driver()), \
                patch.object(subprocess, "run", side_effect=fake_run):
            runpy.run_path(str(Path(__file__).parents[1] / "python/setup.py"))
        manifest = json.loads((root / "ready.json").read_text())
        assert manifest["gpu"] == (mode == "gpu")
        assert manifest["files"]["cache/model.onnx"] == 4
        expected = "onnxruntime-gpu" if mode == "gpu" else "onnxruntime"
        install = [cmd for cmd in commands if "install" in cmd][-1]
        assert expected + "==1.22.1" in install
        assert "onnx-asr==0.10.0" in install
        assert commands[-2][4] == "fetch"
        assert commands[-1][4] == "verify"
        progress = (root / "progress").read_text(encoding="utf8")
        assert "NVIDIA Parakeet TDT 0.6B v2" in progress and "CC BY 4.0" in progress, progress


for scenario in ("cpu", "gpu", "fallback"):
    check(scenario)
