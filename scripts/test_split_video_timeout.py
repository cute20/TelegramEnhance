"""Exercise the streaming watchdog packaged in the standalone video splitter."""
import base64
import importlib
from pathlib import Path
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest


class SplitVideoTimeoutTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.package = tempfile.TemporaryDirectory(prefix="split-timeout-package-")
        cmd = Path(__file__).resolve().parents[1] / "拆分大视频.cmd"
        payload = cmd.read_bytes().rsplit(b"#__SPLIT_ARCHIVE__", 1)[1]
        archive = Path(cls.package.name) / "splitter.pyz"
        archive.write_bytes(base64.b64decode(payload))
        # Import the same module shipped to users, without executing the batch runner.
        sys.path.insert(0, str(archive))
        cls.split = importlib.import_module("split_video")

    @classmethod
    def tearDownClass(cls):
        sys.path.pop(0)
        for name in ("split_video", "clean_opening"):
            sys.modules.pop(name, None)
        zipimport = importlib.import_module("zipimport")
        zipimport._zip_directory_cache.clear()
        cls.package.cleanup()

    def setUp(self):
        self.logs = tempfile.TemporaryDirectory(prefix="split-timeout-logs-")
        self.addCleanup(self.logs.cleanup)
        self.engine = SimpleNamespace(work=Path(self.logs.name), commands=[], timeout=1.0)

    def read_child(self, code):
        with self.split.lines(self.engine, [sys.executable, "-u", "-c", code], "test") as out:
            return [line.strip() for line in out]

    def test_continuous_progress_can_exceed_timeout(self):
        output = self.read_child(
            "import time\n"
            "for i in range(12):\n"
            " print(i, flush=True)\n"
            " time.sleep(0.15)\n"
        )
        self.assertEqual(output, [str(i) for i in range(12)])
        self.assertEqual(self.engine.commands[0]["returncode"], 0)

    def test_silent_process_is_stopped(self):
        start = time.monotonic()
        with self.assertRaisesRegex(self.split.co.Stop, "timed out"):
            self.read_child("import time; time.sleep(15)")
        self.assertLess(time.monotonic() - start, 6)

    def test_process_stalling_after_progress_is_stopped(self):
        start = time.monotonic()
        with self.assertRaisesRegex(self.split.co.Stop, "timed out"):
            self.read_child("import time; print('frame', flush=True); time.sleep(15)")
        self.assertLess(time.monotonic() - start, 6)

    def test_decode_errors_remain_failures(self):
        with self.assertRaisesRegex(self.split.co.Stop, "reported errors"):
            self.read_child("import sys; print('corrupt frame', file=sys.stderr)")


if __name__ == "__main__":
    unittest.main()
