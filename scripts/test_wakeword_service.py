"""Offline safety tests for the Pico neural wake-word model loader."""
import io
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import wakeword_service as worker  # noqa: E402


def make_archive(entries):
    target = io.BytesIO()
    with tarfile.open(fileobj=target, mode="w:bz2") as archive:
        for name, data in entries:
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return target.getvalue()


def valid_entries():
    return [
        (f"{worker.MODEL_ID}/{name}", b"x" * size)
        for name, size in worker.REQUIRED_FILES.items()
    ]


class PhraseValidationTests(unittest.TestCase):
    def test_normalizes_whitespace(self):
        self.assertEqual(worker.safe_phrase("  Hey   Pico  "), "Hey Pico")

    def test_rejects_empty_and_unsafe_phrases(self):
        for phrase in ("", "Pico/../../x", "हैलो", "one two three four five six"):
            with self.subTest(phrase=phrase):
                with self.assertRaises(ValueError):
                    worker.safe_phrase(phrase)

    def test_accepts_english_keywords(self):
        self.assertEqual(worker.safe_phrase("Pico"), "Pico")
        self.assertEqual(worker.safe_phrase("Hey Pico"), "Hey Pico")


class FramingTests(unittest.TestCase):
    def test_read_exact_handles_short_reads(self):
        class ShortReader(io.BytesIO):
            def read(self, size=-1):
                return super().read(min(size, 2))
        self.assertEqual(worker.read_exact(ShortReader(b"abcdef"), 6), b"abcdef")

    def test_read_exact_distinguishes_eof_and_truncation(self):
        self.assertIsNone(worker.read_exact(io.BytesIO(b""), 4))
        with self.assertRaises(EOFError):
            worker.read_exact(io.BytesIO(b"ab"), 4)


class ModelArchiveTests(unittest.TestCase):
    def test_extracts_required_files_and_reuses_valid_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            model_dir = Path(tmp) / "model"
            archive = make_archive(valid_entries())
            with mock.patch.object(worker, "_download_archive", return_value=archive) as download:
                first = worker.prepare_model(model_dir)
                second = worker.prepare_model(model_dir)
            self.assertEqual(set(first), set(worker.REQUIRED_FILES))
            self.assertTrue(all(path.is_file() for path in first.values()))
            self.assertTrue((model_dir / ".pico-model").is_file())
            self.assertEqual(first, second)
            download.assert_called_once()

    def test_refuses_cached_model_without_integrity_marker(self):
        with tempfile.TemporaryDirectory() as tmp:
            model_dir = Path(tmp) / "model"
            model_dir.mkdir()
            for name, size in worker.REQUIRED_FILES.items():
                (model_dir / name).write_bytes(b"x" * size)
            with mock.patch.object(worker, "_download_archive") as download:
                with self.assertRaises(RuntimeError):
                    worker.prepare_model(model_dir)
            download.assert_not_called()

    def test_detects_modified_cached_model_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            model_dir = Path(tmp) / "model"
            archive = make_archive(valid_entries())
            with mock.patch.object(worker, "_download_archive", return_value=archive):
                files = worker.prepare_model(model_dir)
            target = files["tokens.txt"]
            with target.open("ab") as output:
                output.write(b"tampered")
            with mock.patch.object(worker, "_download_archive") as download:
                with self.assertRaisesRegex(RuntimeError, "SHA-256"):
                    worker.prepare_model(model_dir)
            download.assert_not_called()

    def test_rejects_traversal_archive_and_leaves_no_model_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            model_dir = Path(tmp) / "model"
            entries = valid_entries() + [("../escape.txt", b"bad")]
            with mock.patch.object(worker, "_download_archive", return_value=make_archive(entries)):
                with self.assertRaises(RuntimeError):
                    worker.prepare_model(model_dir)
            self.assertFalse(model_dir.exists())
            self.assertFalse((Path(tmp) / "escape.txt").exists())

    def test_refuses_to_overwrite_existing_unverified_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            model_dir = Path(tmp) / "model"
            model_dir.mkdir()
            sentinel = model_dir / "keep.txt"
            sentinel.write_text("keep", encoding="utf-8")
            with mock.patch.object(worker, "_download_archive") as download:
                with self.assertRaises(RuntimeError):
                    worker.prepare_model(model_dir)
            download.assert_not_called()
            self.assertEqual(sentinel.read_text(encoding="utf-8"), "keep")


if __name__ == "__main__":
    unittest.main()
