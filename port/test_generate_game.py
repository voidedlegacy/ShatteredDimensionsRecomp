"""Lightweight generator checks. No game files or toolkit needed."""
import struct
import unittest

from generate_game import dsp_signature, verify_workloads


class GenerationTests(unittest.TestCase):
    def test_only_mixer_can_be_unsupported(self):
        programs = [{"image_id": i, "status": status} for i, status in (
            (502249483, "unsupported"), (270734938, "registered"), (425356566, "registered"))]
        verify_workloads({"programs": programs})
        with self.assertRaises(ValueError):
            verify_workloads({"programs": programs[:-1]})
        programs[1]["status"] = "unsupported"
        with self.assertRaises(ValueError):
            verify_workloads({"programs": programs})

    def test_dsp_signature_uses_file_offset_and_checks_bounds(self):
        stub = bytearray(192)
        struct.pack_into(">I", stub, 28, 52)
        struct.pack_into(">7I", stub, 52, 1, 160, 128, 128, 32, 32, 5)
        stub[160:176] = bytes(range(16))
        self.assertEqual(dsp_signature(bytes(stub)), bytes(range(16)))
        with self.assertRaises(ValueError):
            dsp_signature(bytes(stub[:-1]))
        struct.pack_into(">I", stub, 52 + 24, 4)
        with self.assertRaises(ValueError):
            dsp_signature(bytes(stub))


if __name__ == "__main__":
    unittest.main()
