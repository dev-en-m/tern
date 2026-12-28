import unittest
import urllib.request
from unittest import mock

import compare


def record(path="/a", headers=(), body=b"", method="GET"):
    return compare.normalize(method, path, list(headers), body)


class Compare(unittest.TestCase):
    def test_normalize_ignores_client_headers_and_letter_case(self):
        left = record(headers=[("User-Agent", "tern"), ("X-A", "1"), ("Accept", "*/*")])
        right = record(headers=[("x-a", "1"), ("user-agent", "bruno")])
        self.assertEqual(left, right)

    def test_normalize_ignores_the_order_of_cookies(self):
        self.assertEqual(record(headers=[("Cookie", "b=1; a=2")])["headers"], [("cookie", "a=2; b=1")])

    def test_normalize_keeps_an_explicit_accept_header(self):
        self.assertEqual(record(headers=[("Accept", "text/csv")])["headers"], [("accept", "text/csv")])

    def test_normalize_replaces_the_multipart_boundary(self):
        def part(boundary):
            header = ("Content-Type", f"multipart/form-data; boundary={boundary}")
            return record(headers=[header], body=f"--{boundary}\r\nx\r\n--{boundary}--".encode())

        self.assertEqual(part("one"), part("two"))

    def test_normalize_reads_a_plus_in_a_form_as_a_space(self):
        head = [("Content-Type", "application/x-www-form-urlencoded")]
        self.assertEqual(record(headers=head, body=b"a=b+c"), record(headers=head, body=b"a=b%20c"))
        self.assertNotEqual(record(body=b"a+b"), record(body=b"a%20b"))

    def test_differences_are_empty_for_equal_logs(self):
        self.assertEqual(compare.differences([record()], [record()]), {})

    def test_differences_name_the_request_and_the_field(self):
        found = compare.differences([record(body=b"x")], [record(body=b"y")])
        self.assertEqual(found, {"/a": ["body: Tern 'x', Bruno 'y'"]})

    def test_differences_show_a_request_that_one_program_did_not_send(self):
        found = compare.differences([record("/a?q=1")], [record("/b")])
        self.assertEqual(found, {"/a": ["only Tern sent it"], "/b": ["only Bruno sent it"]})

    def test_differences_show_a_different_count(self):
        found = compare.differences([record(), record()], [record()])
        self.assertEqual(found, {"/a": ["Tern sent it 2 times, Bruno 1 times"]})

    def test_differences_show_a_different_order(self):
        logs = [record("/a"), record("/b")]
        self.assertEqual(list(compare.differences(logs, logs[::-1])), ["order"])

    def test_verdict_separates_new_and_closed_differences(self):
        new, closed = compare.verdict({"/a": ["x"], "/b": ["y"]}, {"/a": "why", "/c": "why"})
        self.assertEqual((new, closed), ({"/b": ["y"]}, ["/c"]))

    def test_server_records_requests_and_gives_the_special_replies(self):
        with compare.Server() as server:
            base = f"http://127.0.0.1:{server.port}"
            with urllib.request.urlopen(f"{base}/oauth/token", data=b"a=1") as reply:
                self.assertIn(b"parity-token", reply.read())
            with urllib.request.urlopen(f"{base}/redirect/start") as reply:
                self.assertTrue(reply.url.endswith("/redirect/end"))
            with urllib.request.urlopen(f"{base}/cookies/set") as reply:
                self.assertEqual(reply.headers.get_all("Set-Cookie")[0], "parity=yes; Path=/")
            log = server.take()
            self.assertEqual([r["path"] for r in log], ["/oauth/token", "/redirect/start", "/redirect/end", "/cookies/set"])
            self.assertEqual(log[0]["body"], "a=1")
            self.assertEqual(server.take(), [])

    def main(self, tern, bruno, known, code=0):
        server = mock.MagicMock()
        server.__enter__.return_value = server
        server.take.side_effect = [tern, bruno]
        done = mock.Mock(returncode=code, stdout="the output")
        with (
            mock.patch.object(compare, "Server", return_value=server),
            mock.patch.object(compare.subprocess, "run", return_value=done),
            mock.patch.object(compare, "KNOWN", known),
            mock.patch("builtins.print") as output,
        ):
            result = compare.main(["--bru", "bru"])
        return result, "\n".join(str(call.args[0]) for call in output.call_args_list)

    def test_main_passes_with_known_differences(self):
        result, text = self.main([record("/a")], [record("/a", body=b"y")], {"/a": "why"})
        self.assertEqual(result, 0)
        self.assertIn("known /a: why", text)

    def test_main_fails_with_a_new_and_a_closed_difference(self):
        result, text = self.main([record("/a")], [record("/a", body=b"y")], {"/b": "why"})
        self.assertEqual(result, 1)
        self.assertIn("DIFFERENT /a", text)
        self.assertIn("CLOSED /b", text)

    def test_main_fails_when_a_program_sends_nothing(self):
        result, text = self.main([], [record()], {}, code=1)
        self.assertEqual(result, 1)
        self.assertIn("the output", text)


if __name__ == "__main__":
    unittest.main()
