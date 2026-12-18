"""Run under system Python. All packages go in the private venv."""
import ctypes
import json
import os
from pathlib import Path
import subprocess
import sys

if not (3, 10) <= sys.version_info[:2] <= (3, 13):
    sys.exit("Install Python 3.12 with venv and put python3.12 on PATH")

root, progress, adapter = sys.argv[1:]
root = Path(root)
python = root / "venv/bin/python"


def stage(message):
    with open(progress, "a", encoding="utf8") as log:
        print(message, file=log)


def cuda():
    try:
        driver = ctypes.CDLL("libcuda.so.1")
        count = ctypes.c_int()
        if driver.cuInit(0) or driver.cuDeviceGetCount(ctypes.byref(count)) or not count.value:
            return False
        for lib in ("libcudart.so.12", "libcublasLt.so.12", "libcudnn.so.9", "libcufft.so.11"):
            ctypes.CDLL(lib)
        return True
    except OSError:
        return False


def pip(*args):
    subprocess.run([python, "-I", "-m", "pip", "--isolated", "--disable-pip-version-check",
                    "--cache-dir", root / "pip-cache", *args], check=True)


stage("Creating the transcription environment")
subprocess.run([sys.executable, "-I", "-m", "venv", root / "venv"], check=True)
gpu = cuda()
for mode in (["gpu", "cpu"] if gpu else ["cpu"]):
    runtime = "onnxruntime-gpu" if mode == "gpu" else "onnxruntime"
    stage(f"Installing onnx-asr and {runtime}")
    other = "onnxruntime" if mode == "gpu" else "onnxruntime-gpu"
    pip("uninstall", "-y", other)
    try:
        pip("install", "--only-binary=:all:", "onnx-asr==0.10.0", runtime + "==1.22.1",
            "huggingface-hub==0.34.4")
        if mode == "gpu":
            subprocess.run([python, "-I", "-c",
                            "import ctypes,onnxruntime as ort,pathlib;"
                            "lib=pathlib.Path(ort.__file__).parent/'capi';"
                            "ctypes.CDLL(str(lib/'libonnxruntime_providers_shared.so'),"
                            "mode=ctypes.RTLD_GLOBAL);"
                            "ctypes.CDLL(str(lib/'libonnxruntime_providers_cuda.so'))"], check=True)
        break
    except subprocess.CalledProcessError:
        if mode == "cpu":
            raise
        stage("CUDA unavailable, switching to CPU")

for action, message in [("fetch", "Downloading NVIDIA Parakeet TDT 0.6B v2 (CC BY 4.0, about 600 MB)"),
                        ("verify", "Checking the cached model offline")]:
    stage(message)
    subprocess.run([python, "-I", "-c", adapter, action, root, mode], check=True)

files = {str(p.relative_to(root)): p.stat().st_size
         for p in (root / "cache").rglob("*")
         if p.is_file() and p.stat().st_size and p.suffix != ".incomplete"}
if not any(name.endswith(".onnx") for name in files):
    raise RuntimeError("Missing cached ONNX weights")
for package in ("onnxruntime", "onnx_asr"):
    module = next((root / "venv/lib").glob(f"python*/site-packages/{package}/__init__.py"))
    files[str(module.relative_to(root))] = module.stat().st_size
pending = root / "ready.tmp"
pending.write_text(json.dumps(dict(gpu=mode == "gpu", files=files)))
os.replace(pending, root / "ready.json")
