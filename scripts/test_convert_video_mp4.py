"""Run the standalone Windows converter against disposable FFmpeg samples."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "转换视频格式为mp4.cmd"
FFMPEG = shutil.which("ffmpeg")
FFPROBE = shutil.which("ffprobe")


@unittest.skipUnless(os.name == "nt" and FFMPEG and FFPROBE, "Windows and FFmpeg required")
class ConvertVideoMp4Test(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="convert-mp4-test-")
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)

    def sample(self, filename, video="libx264", audio="aac", audio_count=1):
        path = self.directory / filename
        args = [FFMPEG, "-v", "error", "-nostdin", "-n", "-f", "lavfi", "-i",
                "testsrc2=size=96x64:rate=12:duration=1", "-f", "lavfi", "-i",
                "sine=frequency=440:sample_rate=48000:duration=1", "-map", "0:v"]
        for _ in range(audio_count):
            args += ["-map", "1:a"]
        args += ["-c:v", video, "-c:a", audio, str(path)]
        subprocess.run(args, check=True, capture_output=True, timeout=30)
        return path

    def convert(self, *arguments):
        self.assertTrue(SCRIPT.is_file(), "The requested converter script has not been created")
        return subprocess.run(
            [os.environ.get("COMSPEC", "cmd.exe"), "/d", "/c", str(SCRIPT),
             "-NoPause", *map(str, arguments)],
            cwd=self.directory, capture_output=True, timeout=90,
        )

    def probe(self, path):
        result = subprocess.run(
            [FFPROBE, "-v", "error", "-show_streams", "-show_format", "-of", "json", str(path)],
            check=True, capture_output=True, timeout=30,
        )
        return json.loads(result.stdout)

    def frame_hashes(self, path):
        result = subprocess.run(
            [FFMPEG, "-v", "error", "-i", str(path), "-map", "0:v:0", "-f", "framemd5", "-"],
            check=True, capture_output=True, timeout=30,
        )
        return [line.rsplit(b",", 1)[-1].strip() for line in result.stdout.splitlines()
                if line and not line.startswith(b"#")]

    def assert_success(self, result):
        self.assertEqual(result.returncode, 0, (result.stdout + result.stderr).decode(errors="replace"))

    def assert_no_temporary_output(self):
        self.assertEqual(list(self.directory.glob(".convert-mp4-*")), [])

    def test_remuxes_chinese_filename_losslessly_and_deletes_source(self):
        source = self.sample("测试 & [01] ! % ' $ ` .MKV", audio_count=2)
        expected_frames = self.frame_hashes(source)
        result = self.convert()
        self.assert_success(result)
        output = source.with_suffix(".mp4")
        self.assertFalse(source.exists())
        self.assertEqual(self.frame_hashes(output), expected_frames)
        streams = self.probe(output)["streams"]
        self.assertEqual([s["codec_name"] for s in streams], ["h264", "aac", "aac"])
        self.assert_no_temporary_output()

    def test_transcodes_codecs_incompatible_with_mp4(self):
        source = self.sample("旧格式.wmv", video="wmv2", audio="wmav2")
        result = self.convert()
        self.assert_success(result)
        self.assertFalse(source.exists())
        data = self.probe(source.with_suffix(".mp4"))
        self.assertEqual([s["codec_name"] for s in data["streams"]], ["h264", "aac"])
        self.assertAlmostEqual(float(data["format"]["duration"]), 1, delta=0.15)
        self.assert_no_temporary_output()

    def test_preserves_existing_mp4_collision_and_does_not_recurse(self):
        source = self.sample("同名.mkv")
        output = source.with_suffix(".mp4")
        output.write_bytes(b"existing result must not be replaced")
        untouched = self.sample("already.MP4")
        nested = self.directory / "subfolder"
        nested.mkdir()
        child = nested / "nested.mkv"
        shutil.copyfile(source, child)
        before = {p: p.read_bytes() for p in (source, output, untouched, child)}
        self.assert_success(self.convert())
        for path, expected in before.items():
            self.assertEqual(path.read_bytes(), expected)
        self.assertFalse(child.with_suffix(".mp4").exists())

    def test_keeps_broken_source_and_continues_with_good_video(self):
        broken = self.directory / "00损坏.avi"
        broken.write_bytes(b"not a valid video")
        source = self.sample("01正常.ts")
        result = self.convert()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(broken.read_bytes(), b"not a valid video")
        self.assertFalse(broken.with_suffix(".mp4").exists())
        self.assertFalse(source.exists())
        self.assertTrue(source.with_suffix(".mp4").is_file())
        self.assert_no_temporary_output()

    def test_ignores_documents_images_and_audio_only_files(self):
        (self.directory / "notes.txt").write_text("keep me", encoding="utf-8")
        subprocess.run([FFMPEG, "-v", "error", "-f", "lavfi", "-i", "sine=duration=1",
                        str(self.directory / "audio_only.mkv")], check=True, capture_output=True)
        subprocess.run([FFMPEG, "-v", "error", "-f", "lavfi", "-i", "color=size=16x16",
                        "-frames:v", "1", str(self.directory / "image.png")],
                       check=True, capture_output=True)
        before = {p: p.read_bytes() for p in self.directory.iterdir()}
        self.assert_success(self.convert())
        self.assertEqual({p: p.read_bytes() for p in self.directory.iterdir()}, before)

    def test_recognizes_video_content_without_a_known_extension(self):
        source = self.sample("recording.mkv").rename(self.directory / "recording.unknown")
        self.assert_success(self.convert())
        self.assertFalse(source.exists())
        self.assertTrue(source.with_suffix(".mp4").is_file())

    def test_accepts_explicit_directory_with_spaces(self):
        nested = self.directory / "指定 [目录] & space"
        nested.mkdir()
        source = self.sample("movie.avi", video="mpeg4").rename(nested / "movie.avi")
        self.assert_success(self.convert("-Directory", nested))
        self.assertFalse(source.exists())
        self.assertTrue(source.with_suffix(".mp4").is_file())

    def test_missing_tool_does_not_change_input(self):
        source = self.sample("original.mkv")
        before = source.read_bytes()
        result = self.convert("-FFmpeg", self.directory / "missing-ffmpeg.exe")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(source.read_bytes(), before)
        self.assertFalse(source.with_suffix(".mp4").exists())

    def test_preserves_text_subtitles(self):
        base = self.sample("base.mp4")
        subtitles = self.directory / "words.srt"
        subtitles.write_text("1\n00:00:00,000 --> 00:00:00,900\n字幕内容\n", encoding="utf-8")
        source = self.directory / "subtitled.mkv"
        subprocess.run([FFMPEG, "-v", "error", "-i", str(base), "-i", str(subtitles),
                        "-map", "0", "-map", "1", "-c", "copy", str(source)],
                       check=True, capture_output=True, timeout=30)
        self.assert_success(self.convert())
        self.assertFalse(source.exists())
        output = source.with_suffix(".mp4")
        self.assertEqual([s["codec_name"] for s in self.probe(output)["streams"]],
                         ["h264", "aac", "mov_text"])
        text = subprocess.run([FFMPEG, "-v", "error", "-i", str(output), "-map", "0:s:0",
                               "-f", "srt", "-"], check=True, capture_output=True, timeout=30)
        self.assertIn("字幕内容", text.stdout.decode("utf-8"))

    def test_video_open_for_writing_is_preserved(self):
        source = self.sample("still-downloading.mkv")
        expected = source.read_bytes()
        with source.open("r+b"):
            result = self.convert()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(source.read_bytes(), expected)
        self.assertFalse(source.with_suffix(".mp4").exists())
        self.assert_no_temporary_output()

    def test_truncated_video_is_not_published_or_deleted(self):
        source = self.sample("truncated.mkv")
        complete = source.read_bytes()
        source.write_bytes(complete[:len(complete) // 2])
        expected = source.read_bytes()
        result = self.convert()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(source.read_bytes(), expected)
        self.assertFalse(source.with_suffix(".mp4").exists())
        self.assert_no_temporary_output()


if __name__ == "__main__":
    unittest.main()
