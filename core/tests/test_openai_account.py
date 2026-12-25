"""Offline checks for the packaged account helper. Never start a real Codex."""
import asyncio
import contextlib
import io
import json
from pathlib import Path
import runpy
import unittest
from unittest.mock import AsyncMock, Mock, patch

HELPER = Path(__file__).resolve().parents[2] / "tools/yuos-openai-account"
api = runpy.run_path(str(HELPER))


class AccountTest(unittest.TestCase):
    def test_only_disclose_email_on_request(self):
        account = {"type": "chatgpt", "email": "me@example.org", "extra": "private"}
        self.assertEqual(api["describe"](account, False), {"status": "signed_in"})
        self.assertEqual(api["describe"](account, True),
                         {"status": "signed_in", "email": "me@example.org"})
        account["email"] = None
        self.assertEqual(api["describe"](account, True), {"status": "signed_in"})

    def test_other_auth_is_not_chatgpt(self):
        self.assertEqual(api["describe"](None, True), {"status": "signed_out"})
        for kind in ("apiKey", "amazonBedrock", "unknown"):
            self.assertEqual(api["describe"]({"type": kind}, True), {"status": "other_auth"})

    def test_login_is_explicit(self):
        with patch("os.geteuid", return_value=1000), patch("os.access", return_value=True), \
                patch("sys.argv", ["helper", "--login"]), patch("os.chdir"), \
                patch("os.execl", side_effect=SystemExit) as execute:
            with self.assertRaises(SystemExit):
                api["main"]()
        binary = api["DESKTOP_CODEX"]
        execute.assert_called_once_with(binary, binary, "login")

    def test_missing_binary(self):
        output = io.StringIO()
        with patch("os.geteuid", return_value=1000), patch("os.access", return_value=False), \
                patch("shutil.which", return_value=None), patch("sys.argv", ["helper"]), \
                contextlib.redirect_stdout(output):
            self.assertEqual(api["main"](), 1)
        self.assertEqual(json.loads(output.getvalue()), {"status": "not_installed"})

    def test_bad_reply_does_not_leak(self):
        output = io.StringIO()
        with patch("os.geteuid", return_value=1000), patch("os.access", return_value=True), \
                patch("sys.argv", ["helper"]), contextlib.redirect_stdout(output), \
                patch.dict(api["main"].__globals__, {"query": self.failed_query}):
            self.assertEqual(api["main"](), 1)
        self.assertEqual(json.loads(output.getvalue()), {"status": "unavailable"})

    @staticmethod
    async def failed_query(binary):
        raise ValueError("private")


class ProtocolTest(unittest.IsolatedAsyncioTestCase):
    def fake_server(self, reply):
        process = Mock()
        process.stdin.drain = AsyncMock()
        process.wait = AsyncMock(return_value=0)
        process.stdout = asyncio.StreamReader()
        process.stdout.feed_data(b'{"id":1,"result":{}}\n{"method":"notice"}\n' + reply)
        process.stdout.feed_eof()
        return process

    async def test_protocol(self):
        process = self.fake_server(b'{"id":2,"result":{"account":null}}\n')
        self.assertIsNone(await api["exchange"](process))
        messages = [json.loads(c.args[0]) for c in process.stdin.write.call_args_list]
        self.assertEqual([msg["method"] for msg in messages],
                         ["initialize", "initialized", "account/read"])
        self.assertEqual(messages[-1]["params"], {"refreshToken": False})

    async def test_malformed_replies(self):
        for reply in (b'{"id":2,"error":{}}', b'{"id":2,"result":{}}', b'invalid'):
            process = self.fake_server(reply + b"\n")
            with self.assertRaises(ValueError):
                await api["exchange"](process)

    async def test_timeout_closes_child(self):
        process = self.fake_server(b"")
        with patch("asyncio.create_subprocess_exec", return_value=process), \
                patch.dict(api["query"].__globals__, {"exchange": self.timeout}):
            with self.assertRaises(TimeoutError):
                await api["query"]("fake")
        process.stdin.close.assert_called_once()
        process.wait.assert_awaited_once()

    @staticmethod
    async def timeout(process):
        raise TimeoutError
