"""The Store smoke check must see the renderer, even when navigation succeeds."""
from pathlib import Path
import sys
import unittest
from urllib.error import HTTPError
from urllib.request import Request, urlopen

sys.path.insert(0, str(Path(__file__).resolve().parent))
from smoke_page import check_page


class SmokePageTests(unittest.TestCase):
    def test_requires_the_callback_for_this_navigation(self):
        def launch(url):
            with self.assertRaises(HTTPError) as early:
                urlopen(Request(url + '/ready', method='POST'), timeout=3)
            with early.exception as response:
                self.assertEqual(response.code, 404)
            with urlopen(url, timeout=3) as page:
                self.assertIn(b'requestAnimationFrame', page.read())
            with self.assertRaises(HTTPError) as wrong:
                urlopen(Request(url + '/other/ready', method='POST'), timeout=3)
            with wrong.exception as response:
                self.assertEqual(response.code, 404)
            with urlopen(Request(url + '/ready', method='POST'), timeout=3) as response:
                self.assertEqual(response.status, 204)

        check_page(launch, timeout=1)

    def test_distinguishes_a_missing_request_from_a_stalled_renderer(self):
        with self.assertRaisesRegex(TimeoutError, 'never requested'):
            check_page(lambda url: None, timeout=0)

        def fetch_only(url):
            with urlopen(url, timeout=3) as page:
                page.read()

        with self.assertRaisesRegex(TimeoutError, 'visible renderer never answered'):
            check_page(fetch_only, timeout=0)
