"""Coverage for the private, offline source-publication reviewer."""
import gzip
import io
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packages/silt-testnet"))
from check_public_sources import Review


class PublicationReview(unittest.TestCase):
    def setUp(self):
        self.review = Review()
        self.review.terms = [b"synthetic-operator"]

    def test_scans_nested_member_contents_and_metadata_without_echoing_private_marker(self):
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode="w") as archive:
            info = tarfile.TarInfo("manual.txt")
            info.uname = "synthetic-operator"
            body = gzip.compress(b"saved by synthetic-operator")
            info.size = len(body)
            archive.addfile(info, io.BytesIO(body))
        self.review.inspect(gzip.compress(stream.getvalue()), "public.tar.gz")
        findings = self.review.findings
        self.assertTrue(any(f["category"] == "operator identity marker" for f in findings))
        self.assertNotIn("synthetic-operator", str(findings))

    def test_public_distribution_is_scanned_without_following_links(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)
            (path / "index.html").write_text("public guide")
            (path / "link").symlink_to("unavailable")
            self.review.distribution(path)
        self.assertEqual(self.review.counts["distribution_files"], 1)
        self.assertEqual([f["category"] for f in self.review.findings], ["distribution contains symlink"])

    def test_old_git_tree_recognizes_private_file_and_public_template(self):
        data = b"100644 .env.example\0" + bytes(20) + b"100644 .env\0" + bytes(20)
        self.review.check_tree(data, "git:" + "0"*40)
        self.assertEqual(len(self.review.findings), 1)
        self.assertIn("historical filename", self.review.findings[0]["category"])
