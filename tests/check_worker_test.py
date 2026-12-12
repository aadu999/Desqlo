import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import check_worker as worker

IMAGE = "sha256:" + "a"*64


class WorkerTest(unittest.TestCase):
    def test_only_local_immutable_volumeless_images(self):
        with patch.object(worker, "docker") as docker:
            with self.assertRaises(ValueError):
                worker.verify("repo:latest")
            docker.assert_not_called()
            docker.return_value = json.dumps([{"Id": IMAGE, "Config": {"Volumes": {"/data": {}}}}])
            with self.assertRaises(ValueError):
                worker.verify(IMAGE)

    def test_manual_or_other_image_ignored(self):
        for image in (None, "sha256:"+"b"*64):
            with patch.object(worker, "run") as run:
                worker.cycle(lambda *_: {"tasks": [{"image":image,"status":"queued"}]}, IMAGE, 30)
                run.assert_not_called()

    def test_no_task_data_in_container_arguments(self):
        task = {"id":str(uuid4()),"image":IMAGE,"revision":0,"status":"queued",
                "title":"secret title","instructions":"private input"}
        def call(path, body):
            if path == "/heartbeat":
                return {}
            if not path:
                return {"tasks":[task]}
            self.assertEqual(body["revision"],task["revision"])
            self.assertEqual(body["image"],IMAGE)
            task.update(status=body["status"],revision=task["revision"]+1)
            return task
        with patch.object(worker, "docker", side_effect=["", '{"Status":"exited","ExitCode":1}', ""]) as docker:
            worker.cycle(call, IMAGE, 30)
            args = docker.call_args_list[0].args
            self.assertEqual(args[-1], IMAGE)
            self.assertIn("--network=none", args)
            self.assertNotIn("private input", str(args))
            self.assertEqual(task["status"],"failed")

    def test_removal_on_cancel_timeout_and_lost_contact(self):
        for timeout, alive in [(30,lambda:False),(0,lambda:True),(30,lambda:1/0)]:
            with patch.object(worker, "docker",return_value='{"Status":"running"}') as docker:
                try:
                    result=worker.run(IMAGE,timeout,alive)
                    self.assertEqual(result is None,timeout!=0)
                except ZeroDivisionError:
                    pass
                self.assertEqual(docker.call_args.args[:3],("rm","--force","--volumes"))
                self.assertEqual(docker.call_args.args[-1],docker.call_args_list[0].args[3])


if __name__ == "__main__":
    unittest.main()
