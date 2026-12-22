"""[LIVE-SCHEDULER-HEAP-STEADY] Which blocks of a `leaks` listing count as leaked."""
import unittest

from lsp_footprint import MAX_CERTAIN_ROOT_BYTES, certain_leaks

LIVE_TABLE = """\
    386 (1.56M) ROOT LEAK: <malloc in hashbrown 0xa70400000> [1622016]
       6 (528 bytes) <malloc in clone 0xab0492160> [96]
          1 (192 bytes) <malloc in clone 0xa5105ea00> [192]
"""
REAL_LEAK = """\
    2 (208 bytes) ROOT LEAK: 0xa6a568000 [112]
       1 (96 bytes) 0xa6a580000 [96]
"""


class LeakCount(unittest.TestCase):
    def test_a_live_hash_table_is_not_a_leak_and_a_small_tree_is(self):
        self.assertEqual(certain_leaks(LIVE_TABLE), 0)
        self.assertEqual(certain_leaks(REAL_LEAK), 208)
        self.assertEqual(certain_leaks(LIVE_TABLE + REAL_LEAK + LIVE_TABLE), 208)
        self.assertEqual(certain_leaks(""), 0)

    def test_the_largest_trusted_root_counts_and_one_byte_more_does_not(self):
        row = "      1 (32.0K) ROOT LEAK: 0xa6a568000 [{}]\n"
        self.assertEqual(certain_leaks(row.format(MAX_CERTAIN_ROOT_BYTES)), MAX_CERTAIN_ROOT_BYTES)
        self.assertEqual(certain_leaks(row.format(MAX_CERTAIN_ROOT_BYTES + 1)), 0)


if __name__ == "__main__":
    unittest.main()
