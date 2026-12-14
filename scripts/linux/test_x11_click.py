import argparse
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import x11_click


class ParsePointTest(unittest.TestCase):
    def test_reads_two_coordinates(self):
        self.assertEqual(x11_click.parse_point('120,-4'), (120, -4))

    def test_refuses_anything_else(self):
        for text in ('120', '1,2,3', 'a,b', '1.5,2'):
            with self.subTest(text=text), self.assertRaises(argparse.ArgumentTypeError):
                x11_click.parse_point(text)


class ParseButtonTest(unittest.TestCase):
    def test_reads_pointer_buttons(self):
        self.assertEqual([x11_click.parse_button(text) for text in ('1', '3', '5')], [1, 3, 5])

    def test_refuses_anything_else(self):
        for text in ('0', '6', 'left', '-1'):
            with self.subTest(text=text), self.assertRaises(argparse.ArgumentTypeError):
                x11_click.parse_button(text)


if __name__ == '__main__':
    unittest.main()
