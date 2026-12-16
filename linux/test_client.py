import asyncio
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import expander
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests" / "reference"))
import monitor


class Client(unittest.IsolatedAsyncioTestCase):
    async def test_authenticated_monitor_pause_resume_and_occupied_encoder(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(expander, "STATE", Path(tmp)), patch.object(expander, "RUN", Path(tmp)):
            worker = expander.Worker({"assistant":"127.0.0.1"}, b"test credential")
            worker.up = True
            server = await asyncio.start_server(worker.connection, "127.0.0.1", 0)
            async with server:
                address = "127.0.0.1:" + str(server.sockets[0].getsockname()[1])
                peer = {"address":address, "secret":"test credential"}
                async def poll(pause):
                    return await asyncio.to_thread(monitor.poll,peer,{"protocol":2,"drain":pause})
                result = await poll(True)
                self.assertTrue(result["remoteDrain"])
                self.assertFalse(worker.accepting())
                self.assertTrue((Path(tmp)/"remote-paused").exists())
                forged = await asyncio.to_thread(monitor.poll,dict(peer,secret="wrong"),{"protocol":2,"drain":False})
                self.assertEqual(forged["state"],"unverified")
                self.assertFalse(worker.accepting())
                await poll(False)
                self.assertTrue(worker.accepting())
                worker.streams = 1
                self.assertFalse(worker.accepting())
                self.assertEqual((await poll(True))["streams"],1)
                await asyncio.to_thread(monitor.poll,peer,{"protocol":2,"drain":False,"maxJobs":3})
                self.assertTrue(worker.accepting())
                worker.cfg["max_jobs"]=2
                worker.streams=2
                self.assertFalse(worker.accepting())
                worker.streams=1
                job="0123456789abcdef"*2
                (Path(tmp)/"skip").write_bytes(bytes.fromhex(job))
                view={"protocol":2,"skipProtocol":1,"drain":False,"videos":[{"id":job,"canSkip":True}]}
                self.assertEqual((await asyncio.to_thread(monitor.poll,peer,view))["skipJob"],job)
                self.assertNotIn("skipJob",await asyncio.to_thread(monitor.poll,peer,dict(view,videos=[])))
                self.assertNotIn("skipJob",await asyncio.to_thread(monitor.poll,peer,dict(view,skipProtocol=0)))


if __name__ == "__main__":
    unittest.main()
