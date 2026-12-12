import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import model_worker as worker


class ModelWorkerTest(unittest.TestCase):
    def setUp(self):
        self.task = {"title": "Review", "instructions": "Assess",
                     "inputs": [{"title": "One", "result": "Findings", "private": "omit"}],
                     "id": str(uuid4()), "role": "review", "status": "running", "revision": 3}

    def test_rejects_untrusted_routes(self):
        for origin in ["http://example.org", "https://a:b@example.org", "file:///tmp", "https://x/a"]:
            with self.assertRaises(ValueError):
                worker.endpoint(origin)

    @patch("model_worker.endpoint")
    def test_incomplete_or_invalid_reviews_fail_closed(self, endpoint):
        client = endpoint.return_value
        response = client.getresponse.return_value
        response.status = 200
        for verdict, finish in [('{"approved":false,"summary":"No"}', "stop"),
                                ('{"approved":"yes","summary":"No"}', "stop"),
                                ('{"approved":true,"summary":"OK"}', "length"),
                                ('unstructured', "stop")]:
            response.read.return_value = json.dumps({"choices": [
                {"finish_reason":finish, "message":{"content":verdict}}]}).encode()
            updates = []

            def call(path, data):
                updates.append(data)
                return {"task":self.task}

            worker.cycle(call, "review", lambda task: worker.generate(
                "https://example.org", "key", "model", "review", task))
            self.assertEqual(updates[-1]["status"], "failed")
            self.assertEqual(updates[-1]["revision"], 4)
            self.assertNotIn("omit", client.request.call_args.kwargs["body"])
        response.status = 307
        with self.assertRaises(ValueError):
            worker.generate("https://example.org", "key", "model", "review", self.task)

    def test_cancelled_progress_stops_before_inference(self):
        def call(path, data):
            if path == "/next":
                return {"task":self.task}
            raise ValueError("revoked")

        with self.assertRaises(ValueError):
            worker.cycle(call, "review", lambda _: self.fail("no inference after rejection"))


if __name__ == "__main__":
    unittest.main()
