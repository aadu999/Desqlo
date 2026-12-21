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

    @patch("model_worker.endpoint")
    def test_unavailable_provider_fails_once_without_substitution(self, endpoint):
        client = endpoint.return_value
        client.getresponse.side_effect = TimeoutError("private upstream detail")
        updates = []

        def call(path, data):
            if path == "/next":
                return {"task": self.task}
            updates.append(data)

        worker.cycle(call, "review", lambda task: worker.generate(
            "http://127.0.0.1", "synthetic", "model", "review", task))
        endpoint.assert_called_once_with("http://127.0.0.1")
        client.request.assert_called_once()
        self.assertEqual([update["status"] for update in updates], ["progress", "failed"])
        self.assertNotIn("private upstream detail", updates[-1]["result"])

    def test_cancelled_progress_stops_before_inference(self):
        def call(path, data):
            if path == "/next":
                return {"task":self.task}
            raise ValueError("revoked")

        with self.assertRaises(ValueError):
            worker.cycle(call, "review", lambda _: self.fail("no inference after rejection"))


class IncidentWorkerTest(unittest.TestCase):
    def setUp(self):
        mock = patch("model_worker.endpoint")
        self.client = mock.start().return_value
        self.addCleanup(mock.stop)
        self.response = self.client.getresponse.return_value
        self.response.status = 200
        self.packet = {"version": 1, "reports": [
            {"ref": "R1", "host": "H1", "build": "B1", "failed": 1, "passed": 9,
             "skipped": 0, "age_seconds": 12, "delay_seconds": 1},
            {"ref": "R2", "host": "H2", "build": "B2", "failed": 0, "passed": 10,
             "skipped": 0, "age_seconds": 0, "delay_seconds": 2}]}
        self.finding = {"hypothesis": "Possible regression", "evidence_refs": ["R1", "R2"],
                        "missing_evidence": "Fixture parity", "next_check": "Try B1 on H2",
                        "expected_outcomes": "A pass weakens a build-only explanation."}
        self.verdict = {"verdict": "supported", "reason": "Useful next comparison",
                        "next_check": "Compare B1 on H2", "evidence_refs": ["R1"]}

    def task(self, focus):
        return {"title": worker.INCIDENT_TITLES[focus], "id": str(uuid4()), "revision": 1,
                "role": "review" if focus == "reviewer" else "analysis", "status": "running",
                "instructions": json.dumps({"kind": "incident_v1", "role": focus, "packet": self.packet}),
                "inputs": [], "snapshot": "private-local"}

    def parent(self, focus):
        return {"title": worker.INCIDENT_TITLES[focus], "result": json.dumps(self.finding),
                "id": "private-parent"}

    def invoke(self, task, content, *, schema=False, **options):
        msg = {"content": content, **options}
        self.response.read.return_value = json.dumps({"choices": [
            {"finish_reason": "stop", "message": msg}]}).encode()
        updates = []

        def call(path, data):
            updates.append(data)
            return {"task": task}

        worker.cycle(call, task["role"], lambda t: worker.generate(
            "http://127.0.0.1", "fixture", "model", t["role"], t, incident_json_schema=schema))
        return updates[-1]

    def sent(self):
        body = self.client.request.call_args.kwargs["body"]
        self.assertNotIn("private-", body)
        request = json.loads(body)
        self.assertNotIn("tools", request)
        system, user = request["messages"]
        data = json.loads(user["content"])
        self.assertEqual(json.loads(data["instructions"])["packet"], self.packet)
        return system["content"], data["inputs"]

    def test_optional_schema_is_incident_only_and_still_validates(self):
        for focus, obj in [("revision", self.finding), ("reviewer", self.verdict)]:
            task = self.task(focus)
            if focus == "reviewer":
                task["inputs"] = [self.parent("revision")]
            self.invoke(task, json.dumps(obj))
            self.assertNotIn("response_format", json.loads(self.client.request.call_args.kwargs["body"]))
            bad = json.dumps(dict(obj, evidence_refs=["R2"]))
            self.assertEqual(self.invoke(task, bad, schema=True)["status"], "failed")
            fmt = json.loads(self.client.request.call_args.kwargs["body"])["response_format"]
            self.assertEqual(fmt["type"], "json_schema")
            self.assertIs(fmt["json_schema"]["strict"], True)
            spec = fmt["json_schema"]["schema"]
            self.assertIs(spec["additionalProperties"], False)
            self.assertEqual(set(spec["required"]), set(obj))
            fields = spec["properties"]
            self.assertEqual(set(fields), set(obj))
            self.assertEqual(fields["evidence_refs"]["items"]["enum"], ["R1", "R2"])
            if focus == "reviewer":
                self.assertEqual(fields["verdict"]["enum"], ["supported", "insufficient", "reject"])
        ordinary = dict(self.task("revision"), title="General", instructions="Summarize")
        self.invoke(ordinary, "Summary", schema=True)
        self.assertNotIn("response_format", json.loads(self.client.request.call_args.kwargs["body"]))
        self.assertEqual(self.client.request.call_count, 5)

    def test_parallel_analysts_independent_inputs(self):
        for focus, purpose in [("revision", "build or dependency"), ("host", "host or fixture")]:
            update = self.invoke(self.task(focus), json.dumps(self.finding))
            self.assertEqual(update["status"], "completed")
            self.assertEqual(json.loads(update["result"]), self.finding)
            system, inputs = self.sent()
            self.assertIn(purpose, system)
            self.assertEqual(inputs, [])

    def test_independent_review_preserves_reasons(self):
        task = self.task("reviewer")
        for focus in ("revision", "host"):
            task["inputs"].append(self.parent(focus))
            for verdict in ("supported", "reject", "insufficient"):
                obj = dict(self.verdict, verdict=verdict)
                update = self.invoke(task, json.dumps(obj))
                self.assertEqual(update["status"], "completed" if verdict == "supported" else "failed")
                self.assertEqual(json.loads(update["result"]), obj)
                system, inputs = self.sent()
                self.assertIn("Independently assess", system)
                self.assertEqual(len(inputs), len(task["inputs"]))

    def test_unapproved_packet_or_parent_never_sent(self):
        task = self.task("reviewer")
        task["inputs"] = [self.parent("revision")]
        task["inputs"][0]["result"] = json.dumps(dict(self.finding, evidence_refs=["R1", "R3"]))
        self.assertEqual(self.invoke(task, json.dumps(self.verdict))["status"], "failed")
        task = self.task("revision")
        task["inputs"] = [self.parent("host")]
        self.assertEqual(self.invoke(task, json.dumps(self.finding))["status"], "failed")
        for field, value in [("suite", "private-suite"), ("host", "private-name"),
                             ("build", "sha"), ("failed", True), ("age_seconds", -1)]:
            row = self.packet["reports"][0]
            self.packet["reports"][0] = {**row, field: value}
            self.assertEqual(self.invoke(self.task("host"), json.dumps(self.finding))["status"], "failed")
            self.packet["reports"][0] = row
        self.client.request.assert_not_called()

    def test_invalid_answer_fails_once_without_disclosing_text(self):
        task = self.task("revision")
        bad = [dict(self.finding, evidence_refs=refs) for refs in
               [[], ["R2"], ["R1", "R1"], ["R1", "R3"], ["R1", {}], "R1"]]
        bad += [dict(self.finding, hypothesis=text) for text in
                ["", "  ", "private-\n", "é" * 241, 42]]
        bad += [dict(self.finding, tool="private-action"), self.verdict]
        raw = [json.dumps(obj) for obj in bad]
        raw += [" " * 4001 + json.dumps(self.finding),
                '{"hypothesis":"private-duplicate",' + json.dumps(self.finding)[1:]]
        for answer in raw:
            result = self.invoke(task, answer)
            self.assertEqual(result["status"], "failed")
            self.assertNotIn("private-", result["result"])
        for key in ("function_call", "tool_calls", "refusal"):
            self.assertEqual(self.invoke(task, json.dumps(self.finding), **{key: "bad"})["status"], "failed")
        self.assertEqual(self.client.request.call_count, len(raw) + 3)


if __name__ == "__main__":
    unittest.main()
