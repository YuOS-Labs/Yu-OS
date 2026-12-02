"""Object-reference and structural wire conformance tests."""

from __future__ import annotations

import unittest
from unittest import mock

from yuos_sdk import objects
from yuos_sdk.generated import (
    Manifest,
    validate_object_ref,
)


def _reference() -> dict[str, str]:
    return {"app_id": "notes", "object_type": "note", "object_id": "x"}


class ObjectReferenceTests(unittest.TestCase):
    def test_canonical_round_trip(self) -> None:
        ref = _reference()
        uri = objects.format_reference(ref)
        self.assertEqual(uri, "app://notes/note?id=x")
        self.assertEqual(objects.parse_reference(uri), ref)
        validate_object_ref(ref)

    def test_maximum_components_and_uri_ceiling(self) -> None:
        reference = {
            "app_id": "a" * 128,
            "object_type": "a" * 64,
            "object_id": "\u00e9" * 512,
            "revision": "\u00e9" * 64,
        }
        uri = objects.format_reference(reference)
        self.assertEqual(len(uri.encode("utf-8")), 3669)
        self.assertEqual(objects.parse_reference(uri), reference)
        with self.assertRaises(objects.ObjectRefError):
            objects.parse_reference("app://notes/note?id=" + "x" * 4096)

    def test_surrogates_are_never_replacement_encoded(self) -> None:
        for text in ("\ud800", "\udfff", "x\ud800", "\ud800\udc00"):
            for field in ("object_id", "revision"):
                reference = _reference()
                reference[field] = text
                with self.subTest(text=repr(text), field=field):
                    with self.assertRaises(objects.ObjectRefError):
                        objects.format_reference(reference)
            with self.assertRaises(objects.ObjectRefError):
                objects.parse_reference("app://notes/note?id=" + text)

    def test_legacy_manifest_and_unrevisioned_reference_remain_compatible(self) -> None:
        self.assertIn("objects", Manifest.__optional_keys__)
        self.assertEqual(Manifest.__required_keys__, {"id", "version", "name"})
        reference = objects.parse_reference("app://notes/note?id=x")
        self.assertNotIn("revision", reference)
        self.assertNotIn("wire_version", reference)

    def test_helpers_are_pure_and_reject_non_string_uris(self) -> None:
        with mock.patch("builtins.open", side_effect=AssertionError("unexpected file access")), mock.patch(
            "subprocess.run", side_effect=AssertionError("unexpected subprocess")
        ):
            reference = _reference()
            self.assertEqual(objects.parse_reference(objects.format_reference(reference)), reference)
        for value in (None, 1, b"app://notes/note?id=x"):
            with self.assertRaises(objects.ObjectRefError):
                objects.parse_reference(value)

