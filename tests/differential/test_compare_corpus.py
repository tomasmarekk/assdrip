import json
import unittest

from compare_corpus import compare


class CorpusTests(unittest.TestCase):
    profile = "a" * 64
    imported = {"path": "panel.obj"}
    fitted = {"path": "coat.glb", "action": {"kind": "fit"}}
    raw = dict(file="panel.obj", profile=profile, stage="import", ms=1, faces=2,
               pair=True, copy=False, size=[1.0, 0.1, 0.5])
    row = dict(raw, file="coat.glb", stage="reference", crossed=0,
               strain=dict(scale=1., p01=0.8, p99=1., max=1., maxEdge=[2, 0],
                           maxRestMm=3., maxFittedMm=3.),
               depth={"inside": 0, "depthMm": -0.0})

    def test_order_and_top_level_time(self):
        old = [self.raw, self.row]
        new = [dict(reversed(list(dict(r, ms=100).items()))) for r in old]
        self.assertEqual(compare([self.imported, self.fitted], self.profile,
                                 map(json.dumps, old), map(json.dumps, new)), 0)

    def test_identical_errors_are_counted(self):
        failed = dict(self.row, crossed=1, error=["AD_STUDIO", "1 crossing faces at worst"])
        lines = [json.dumps(failed)]
        self.assertEqual(compare([self.fitted], self.profile, lines, lines), 1)
        with self.assertRaises(ValueError):
            compare([self.fitted], self.profile, lines, [json.dumps(self.row)])

    def test_missing_extra_or_corrupt_records(self):
        item = json.dumps(self.row)
        for lines in ([], [item, item], ['{"ms": 1, ' + item[1:]], ["{"]):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                compare([self.fitted], self.profile, lines, lines)

    def test_wrong_input_or_unfinished_fit_in_both_runs(self):
        for field in (dict(file="other"), dict(profile="b" * 64), dict(ms=False),
                      dict(stage="fit"), dict(crossed=False), dict(crossed=1), dict(error=[])):
            lines = [json.dumps(dict(self.row, **field))]
            with self.subTest(field=field), self.assertRaises(ValueError):
                compare([self.fitted], self.profile, lines, lines)

    def test_values_are_exact(self):
        for field in (dict(pair=1), dict(depth=dict(inside=0, depthMm=0.0)),
                      dict(depth=dict(inside=1, depthMm=-0.0)), dict(extra=0)):
            with self.subTest(field=field), self.assertRaises(ValueError):
                compare([self.fitted], self.profile, [json.dumps(self.row)],
                        [json.dumps(dict(self.row, **field))])

    def test_partial_fit_cannot_pass_even_when_identical(self):
        for key in ("faces", "size", "pair", "copy", "strain", "crossed"):
            lines = [json.dumps({k: v for k, v in self.row.items() if k != key})]
            with self.subTest(key=key), self.assertRaises(ValueError):
                compare([self.fitted], self.profile, lines, lines)

    def test_motion_requires_ordered_samples_with_no_intersections(self):
        row = dict(self.row, stage="motion")
        lines = [json.dumps(dict(row, clips={"Walk": [[0, 0], [3, 0], [4, 0]]}))]
        self.assertEqual(compare([self.fitted], self.profile, lines, lines), 0)
        for clips in (None, {}, {"Walk": []}, {"Walk": [[1, 0]]}, {"Walk": [[0, 0], [0, 0]]},
                      {"Walk": [[0, 0], [1, 8]]}, {"Walk": [[0]]}, {"Walk": [[0, False]]}):
            lines = [json.dumps(row if clips is None else dict(row, clips=clips))]
            with self.subTest(clips=clips), self.assertRaises(ValueError):
                compare([self.fitted], self.profile, lines, lines)


if __name__ == "__main__":
    unittest.main()
