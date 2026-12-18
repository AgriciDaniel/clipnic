"""Clipnic's local Parakeet adapter. Only setup may fetch files."""
from array import array
import json
import os
from pathlib import Path
import subprocess
import sys
import wave

RATE = 16000
MODEL = "nemo-parakeet-tdt-0.6b-v2"


def load(root, gpu, offline):
    cache = root / "cache"
    os.environ.update(HF_HOME=str(cache), HF_HUB_CACHE=str(cache / "hub"),
                      HUGGINGFACE_HUB_CACHE=str(cache / "hub"),
                      HF_HUB_OFFLINE=str(int(offline)), HF_HUB_DISABLE_IMPLICIT_TOKEN="1",
                      HF_HUB_DISABLE_TELEMETRY="1", HF_HUB_DISABLE_XET="1")
    import onnx_asr
    providers = ["CPUExecutionProvider"]
    if gpu:
        providers.insert(0, "CUDAExecutionProvider")
    return onnx_asr.load_model(MODEL, quantization="int8",
                               providers=providers).with_timestamps()


def samples(data):
    import numpy as np
    return np.frombuffer(data, dtype="<i2").astype(np.float32) / 32768


def decode(stream, model, convert=samples):
    words = []
    while data := stream.readframes(30 * RATE):

        # Leave audio after the quietest 100 ms in the last five seconds
        # for the next window. tell() counts samples, including skipped silence.
        start = stream.tell() - len(data) // 2
        if stream.tell() < stream.getnframes():
            tail = array("h", data[-10 * RATE:])
            if sys.byteorder == "big":
                tail.byteswap()
            step = RATE // 10
            quiet = min(range(0, len(tail), step),
                        key=lambda pos: sum(map(abs, tail[pos:pos + step])))
            cut = 25 * RATE + quiet + step // 2
            stream.setpos(start + cut)
            data = data[:2 * cut]
        if not any(data):
            continue
        result = model.recognize(convert(data), sample_rate=RATE)
        boundary = True
        for token, seconds in zip(result.tokens or [], result.timestamps or [], strict=True):
            boundary |= token.startswith((" ", "▁"))
            piece = token.lstrip("▁ ").strip()
            if not piece:
                continue
            at = round(start / RATE + float(seconds), 3)
            end = round(min(at + 0.08, stream.tell() / RATE), 3)
            if end <= at:
                continue
            if boundary:
                if words and words[-1]["s"] < at:
                    words[-1]["e"] = min(words[-1]["e"], at)
                words.append(dict(w=piece, s=at, e=end))
                boundary = False
            else:
                words[-1]["w"] += piece
                words[-1]["e"] = end
    return words


def transcribe(root, media, directory):
    wav = directory / "in.wav"
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(media.absolute()),
                    "-vn", "-ac", "1", "-ar", str(RATE), "-c:a", "pcm_s16le", str(wav)],
                   check=True)
    gpu = json.loads((root / "ready.json").read_text())["gpu"]
    with wave.open(str(wav)) as stream:
        words = decode(stream, load(root, gpu, True))
    output = directory / "words.json"
    output.write_text(json.dumps({"words": words}))
    print("words json:", output)


if __name__ == "__main__":
    action, folder, *args = sys.argv[1:]
    root = Path(folder)
    if action == "run":
        transcribe(root, *map(Path, args))
    elif action in ("fetch", "verify"):
        load(root, args == ["gpu"], action == "verify")
