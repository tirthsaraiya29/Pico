#!/usr/bin/env python3
"""Isolated Sherpa-ONNX streaming wake-word worker for Pico.

Protocol: stdin receives little-endian u32 sample counts followed by mono
little-endian int16 PCM at 16 kHz. stdout emits one JSON object per line.
No microphone or network access is performed here except the first-run model
fetch from the fixed upstream HTTPS release URL.
"""
from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import struct
import sys
import tarfile
import tempfile
import time
from typing import BinaryIO
from urllib.request import Request, urlopen

MODEL_ID = "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01"
MODEL_URL = (
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/"
    + MODEL_ID
    + ".tar.bz2"
)
MAX_ARCHIVE_BYTES = 32 * 1024 * 1024
MAX_MODEL_BYTES = 20 * 1024 * 1024
MAX_ARCHIVE_EXPANDED_BYTES = 64 * 1024 * 1024
MAX_MEMBER_BYTES = 15 * 1024 * 1024
MAX_AUDIO_SAMPLES = 8192
SAMPLE_RATE = 16000
COOLDOWN_SECONDS = 1.1
REQUIRED_FILES = {
    "tokens.txt": 2048,
    "bpe.model": 16 * 1024,
    "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx": 100 * 1024,
    "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx": 100 * 1024,
    "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx": 80 * 1024,
}


def emit(kind: str, **fields: object) -> None:
    sys.stdout.write(json.dumps({"type": kind, **fields}, ensure_ascii=True) + "\n")
    sys.stdout.flush()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def safe_phrase(value: str) -> str:
    phrase = " ".join(value.split())
    if not phrase or len(phrase) > 64:
        raise ValueError("Wake phrase must contain 1–64 characters.")
    if not phrase.isascii() or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 '-]{0,63}", phrase):
        raise ValueError("The bundled wake model supports English letters, digits, spaces and apostrophes.")
    if len(phrase.split()) > 5:
        raise ValueError("Use a wake phrase of at most five words.")
    return phrase


def _download_archive() -> bytes:
    request = Request(
        MODEL_URL,
        headers={"User-Agent": "Pico-WakeWord/1.0", "Accept": "application/octet-stream"},
    )
    with urlopen(request, timeout=40) as response:
        final_url = response.geturl()
        if not final_url.startswith("https://"):
            raise RuntimeError("Model download did not remain on HTTPS.")
        declared = response.headers.get("Content-Length")
        if declared and int(declared) > MAX_ARCHIVE_BYTES:
            raise RuntimeError("Upstream model archive exceeds the 32 MiB safety limit.")
        chunks: list[bytes] = []
        total = 0
        while True:
            chunk = response.read(1024 * 1024)
            if not chunk:
                break
            total += len(chunk)
            if total > MAX_ARCHIVE_BYTES:
                raise RuntimeError("Upstream model archive exceeded the 32 MiB safety limit.")
            chunks.append(chunk)
    return b"".join(chunks)


def prepare_model(model_dir: Path) -> dict[str, Path]:
    model_dir = model_dir.expanduser().resolve()
    existing = {name: model_dir / name for name in REQUIRED_FILES}
    if all(path.is_file() and path.stat().st_size >= REQUIRED_FILES[name]
           for name, path in existing.items()):
        marker = model_dir / ".pico-model"
        try:
            marker_lines = marker.read_text(encoding="ascii").splitlines()
        except (OSError, UnicodeError):
            raise RuntimeError("Cached wake model is missing its integrity marker.") from None
        if (
            len(marker_lines) != 2 + len(REQUIRED_FILES)
            or marker_lines[0] != MODEL_ID
            or not re.fullmatch(r"[0-9a-f]{64}", marker_lines[1])
        ):
            raise RuntimeError("Cached wake model failed its integrity manifest check.")
        for index, name in enumerate(sorted(REQUIRED_FILES), start=2):
            expected = f"{name} {sha256_file(existing[name])}"
            if marker_lines[index] != expected:
                raise RuntimeError(f"Cached wake model file failed its SHA-256 check: {name}")
        return existing

    if model_dir.exists():
        if not model_dir.is_dir() or any(model_dir.iterdir()):
            raise RuntimeError(
                f"Model directory contains unverified files and was left untouched: {model_dir}"
            )
        model_dir.rmdir()

    model_dir.parent.mkdir(parents=True, exist_ok=True)
    archive = _download_archive()
    staging = Path(tempfile.mkdtemp(prefix=".pico-kws-stage-", dir=model_dir.parent))
    try:
        found: set[str] = set()
        total_written = 0
        declared_total = 0
        member_count = 0
        with tarfile.open(fileobj=io.BytesIO(archive), mode="r:bz2") as tar:
            for member in tar:
                member_count += 1
                if member_count > 256:
                    raise RuntimeError("Model archive contains too many entries.")
                if member.size < 0 or member.size > MAX_MEMBER_BYTES:
                    raise RuntimeError("Model archive contains an oversized entry.")
                declared_total += member.size
                if declared_total > MAX_ARCHIVE_EXPANDED_BYTES:
                    raise RuntimeError("Model archive declares an oversized expanded payload.")
                path = PurePosixPath(member.name)
                if path.is_absolute() or ".." in path.parts:
                    raise RuntimeError("Model archive contains an unsafe path.")
                if member.issym() or member.islnk() or member.isdev() or member.isfifo():
                    raise RuntimeError("Model archive contains a non-regular filesystem entry.")
                name = path.name
                if name not in REQUIRED_FILES:
                    continue
                if member.name != f"{MODEL_ID}/{name}" or not member.isfile():
                    raise RuntimeError("Model archive layout does not match the pinned model.")
                if name in found or member.size > MAX_MEMBER_BYTES:
                    raise RuntimeError("Model archive contains a duplicate or oversized model file.")
                source = tar.extractfile(member)
                if source is None:
                    raise RuntimeError(f"Cannot read model file: {name}")
                target = staging / name
                written = 0
                with target.open("xb") as output:
                    while True:
                        chunk = source.read(1024 * 1024)
                        if not chunk:
                            break
                        written += len(chunk)
                        if written > member.size or written > MAX_MEMBER_BYTES:
                            raise RuntimeError(f"Invalid size while extracting {name}.")
                        output.write(chunk)
                if written != member.size or written < REQUIRED_FILES[name]:
                    raise RuntimeError(f"Model file failed its size check: {name}")
                total_written += written
                if total_written > MAX_MODEL_BYTES:
                    raise RuntimeError("Extracted model exceeds the 20 MiB safety limit.")
                found.add(name)

        missing = set(REQUIRED_FILES) - found
        if missing:
            raise RuntimeError("Model archive is missing required files: " + ", ".join(sorted(missing)))
        manifest_lines = [
            MODEL_ID,
            hashlib.sha256(archive).hexdigest(),
        ]
        for name in sorted(REQUIRED_FILES):
            manifest_lines.append(f"{name} {sha256_file(staging / name)}")
        (staging / ".pico-model").write_text(
            "\n".join(manifest_lines) + "\n",
            encoding="ascii",
        )
        try:
            os.chmod(staging, 0o700)
            for path in staging.iterdir():
                os.chmod(path, 0o600)
        except OSError:
            pass
        os.replace(staging, model_dir)
    except Exception:
        shutil.rmtree(staging, ignore_errors=True)
        raise
    return {name: model_dir / name for name in REQUIRED_FILES}


def create_keywords(model: dict[str, Path], phrase: str) -> Path:
    import sherpa_onnx

    encoded = sherpa_onnx.text2token(
        [phrase.upper()],
        tokens=str(model["tokens.txt"]),
        tokens_type="bpe",
        bpe_model=str(model["bpe.model"]),
    )
    if len(encoded) != 1 or not encoded[0]:
        raise RuntimeError("The wake phrase could not be encoded by the model vocabulary.")
    # Alias is fixed and independent from the display phrase or filesystem path.
    keyword_line = " ".join(encoded[0]) + " @pico\n"
    digest = hashlib.sha256(phrase.encode("utf-8")).hexdigest()[:16]
    keyword_file = model["tokens.txt"].parent / f"keywords-{digest}.txt"
    temporary_name = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w", encoding="utf-8", dir=keyword_file.parent,
            prefix=".pico-keywords-", suffix=".tmp", delete=False
        ) as temporary:
            temporary_name = temporary.name
            temporary.write(keyword_line)
            temporary.flush()
            os.fsync(temporary.fileno())
        os.replace(temporary_name, keyword_file)
    finally:
        if temporary_name and os.path.exists(temporary_name):
            os.unlink(temporary_name)
    return keyword_file


def create_spotter(model: dict[str, Path], keyword_file: Path, threshold: float, threads: int):
    import sherpa_onnx

    return sherpa_onnx.KeywordSpotter(
        tokens=str(model["tokens.txt"]),
        encoder=str(model["encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"]),
        decoder=str(model["decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"]),
        joiner=str(model["joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx"]),
        keywords_file=str(keyword_file),
        num_threads=max(1, min(threads, 4)),
        sample_rate=SAMPLE_RATE,
        feature_dim=80,
        keywords_score=1.0,
        keywords_threshold=threshold,
        provider="cpu",
    )


def read_exact(stream: BinaryIO, size: int) -> bytes | None:
    data = bytearray()
    while len(data) < size:
        chunk = stream.read(size - len(data))
        if not chunk:
            if not data:
                return None
            raise EOFError("PCM stream ended in the middle of a frame.")
        data.extend(chunk)
    return bytes(data)


def run(args: argparse.Namespace) -> int:
    phrase = safe_phrase(args.phrase)
    if not 0.05 <= args.threshold <= 0.95:
        raise ValueError("Wake threshold must be between 0.05 and 0.95.")

    import numpy as np
    import sherpa_onnx

    model = prepare_model(Path(args.model_dir))
    keywords_file = create_keywords(model, phrase)
    spotter = create_spotter(model, keywords_file, args.threshold, args.threads)
    stream = spotter.create_stream()
    emit("ready", phrase=phrase, model=MODEL_ID, sample_rate=SAMPLE_RATE, provider="cpu")

    last_trigger = 0.0
    source = sys.stdin.buffer
    while True:
        header = read_exact(source, 4)
        if header is None:
            return 0
        count = struct.unpack("<I", header)[0]
        if count == 0 or count > MAX_AUDIO_SAMPLES:
            raise RuntimeError(f"Invalid PCM frame sample count: {count}")
        raw = read_exact(source, count * 2)
        if raw is None:
            raise EOFError("PCM stream ended before the audio frame.")
        samples = np.frombuffer(raw, dtype="<i2").astype(np.float32) / 32768.0
        stream.accept_waveform(SAMPLE_RATE, samples)
        while spotter.is_ready(stream):
            spotter.decode_stream(stream)
        result = spotter.get_result(stream)
        keyword = getattr(result, "keyword", "").strip()
        if keyword:
            spotter.reset_stream(stream)
            now = time.monotonic()
            if now - last_trigger >= COOLDOWN_SECONDS:
                last_trigger = now
                emit("wake", phrase=phrase, keyword=keyword)
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--model-dir", required=True)
    parser.add_argument("--phrase", required=True)
    parser.add_argument("--threshold", type=float, default=0.25)
    parser.add_argument("--threads", type=int, default=1)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument(
        "--verify-model",
        action="store_true",
        help="Download, validate, tokenize against, and instantiate the configured model.",
    )
    args = parser.parse_args()
    try:
        if args.self_test:
            import numpy  # noqa: F401
            import sherpa_onnx
            if not hasattr(sherpa_onnx, "KeywordSpotter") or not hasattr(sherpa_onnx, "text2token"):
                raise RuntimeError("Installed sherpa-onnx is missing keyword-spotter APIs.")
            if not 0.05 <= args.threshold <= 0.95:
                raise ValueError("Wake threshold must be between 0.05 and 0.95.")
            if args.verify_model:
                phrase = safe_phrase(args.phrase)
                model = prepare_model(Path(args.model_dir))
                keywords_file = create_keywords(model, phrase)
                spotter = create_spotter(model, keywords_file, args.threshold, args.threads)
                spotter.create_stream()
                print(f"wake model ready: {MODEL_ID}; phrase={phrase}; provider=cpu")
            else:
                print(f"wake runtime ready: sherpa-onnx {getattr(sherpa_onnx, '__version__', 'unknown')}")
            return 0
        return run(args)
    except Exception as exc:
        emit("error", message=str(exc)[:1200])
        print(f"Pico wake-word worker: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
