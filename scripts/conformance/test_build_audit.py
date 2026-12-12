import tempfile
import unittest
from pathlib import Path

from build_audit import audit, check_idle


class BuildAuditTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.file = Path(directory.name) / "log"
        self.candidate = Path("/rust/bin/cmake")

    def test_interleaved(self):
        self.file.write_text(
            '7 execve("/rust/bin/cmake", [], [] <unfinished ...>\n'
            '8 execve("/bin/sh", [], []) = 0\n'
            '7 <... execve resumed>) = 0\n'
        )
        self.assertEqual(audit(self.file, self.candidate), 1)
        with self.assertRaises(SystemExit):
            audit(self.file, self.candidate, idle=True)

    def test_bad_traces(self):
        for trace in [
            '',
            '7 execve("/rust/bin/cmake", [], []) = -1 ENOENT\n',
            '7 execve("/rust/bin/cmake", [], [] <unfinished ...>\n',
            '7 execve("/usr/bin/cmake", [], []) = 0\n',
            '7 execve("/rust/bin/cmake", [], []) = 0\n8 execveat(3, "", [], [], AT_EMPTY_PATH) = 0\n',
            '7 execve("/rust/bin/cmake", [], []) = 0\n8 execve("/path"..., [], []) = 0\n',
        ]:
            with self.subTest(trace=trace), self.assertRaises(SystemExit):
                self.file.write_text(trace)
                audit(self.file, self.candidate)

    def test_reconfigure_is_work(self):
        self.file.write_text(f"ninja: Entering directory `{self.file.parent}/build'\n"
                             "[1/1] Re-running CMake...\nninja: no work to do.\n")
        with self.assertRaises(SystemExit):
            check_idle(self.file)
