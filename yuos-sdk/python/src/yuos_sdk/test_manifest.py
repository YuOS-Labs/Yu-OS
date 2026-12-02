import unittest

from . import manifest


class PermissionManifestTests(unittest.TestCase):
    def test_valid_coarse_permissions_are_accepted(self) -> None:
        manifest.validate_permissions({"permissions": []})
        manifest.validate_permissions({"permissions": ["network", "files", "ai", "memory"]})

    def test_invalid_or_duplicate_permissions_are_rejected(self) -> None:
        for invalid in [
            {"permissions": "network"},
            {"permissions": ["fs.read"]},
            {"permissions": ["network", "network"]},
            {"permissions": [123]},
        ]:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                manifest.validate_permissions(invalid)

