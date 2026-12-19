"""Exercise a real installed ComfyUI adapter against an isolated queue, without GPU access."""
import argparse
import json
import runpy
from http.server import ThreadingHTTPServer
from pathlib import Path
from threading import Thread


class Finished(Exception):
    pass


def verify(runtime, bundle, output, local_only):
    manifest = json.loads((bundle / "package/manifest.json").read_bytes())
    name = manifest["pluginId"].removeprefix("local.bgx.")
    case = {"minimax-h3-r2v": "turbo", "echov3-flash": "driving-audio"}[name]
    root = Path(__file__).resolve().parents[1] / "packages/workflow-adapters" / name
    helper = runpy.run_path(str(root / "verify_local.py"))
    calls = []
    mine = [1, case, {}, {"client_id": case}]
    foreign = [2, "another-job", {}, {"client_id": "another-client"}]

    class Queue(helper["LocalComfy"]):
        def do_GET(self):
            calls.append((self.command, self.path))
            assert self.path == "/queue"
            self.reply(self.server.queue)

        def do_POST(self):
            calls.append((self.command, self.path))
            if self.path == "/queue":
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                assert body == {"delete": [case]}
                self.reply({})
            else:
                super().do_POST()

    class Check(helper["Sdk"]):
        def invoke(self, op, request_id, payload, media=None, original=None):
            if op != "query":
                return super().invoke(op, request_id, payload, media, original)
            assert calls.count(("POST", "/prompt")) == 1
            calls.clear()
            if local_only:
                response = super().invoke("cancel", case+"-local", payload, original=original)
                assert response == {"outcome": "local_only"} and not calls
                raise Finished
            for label, running, waiting in [
                ("running", [mine], [foreign]),
                ("foreign", [], [[1, case, {}, {"client_id": "other"}]]),
                ("ambiguous", [], [mine, mine]),
                ("gone", [], [foreign]),
            ]:
                server.queue = dict(queue_running=running, queue_pending=waiting)
                try:
                    super().invoke("cancel", case+"-"+label, payload, original=original)
                except RuntimeError as error:
                    assert "UNSUPPORTED_FEATURE" in str(error), error
                else:
                    raise AssertionError(label)
                assert calls == [("GET", "/queue")], calls
                calls.clear()
            server.queue = dict(queue_running=[], queue_pending=[mine, foreign])
            response = super().invoke("cancel", case+"-queued", payload, original=original)
            assert response == {"outcome": "remote_requested"}, response
            assert calls == [("GET", "/queue"), ("POST", "/queue")], calls
            raise Finished

    output.mkdir(parents=True)
    with ThreadingHTTPServer(("127.0.0.1", 0), Queue) as server:
        server.requests = []
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            sdk = Check(runtime, bundle, output, "http://127.0.0.1:" + str(server.server_port))
            helper["fixtures"](sdk.ws)
            contract = next(c for c in sdk.catalog["capabilityContracts"] if c["localId"] == case)
            sdk.check(contract, server)
        except Finished:
            print(name, manifest["version"], "local_only" if local_only else "remote_requested", "OK")
        else:
            raise AssertionError("cancel was not exercised")
        finally:
            server.shutdown()


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions must be enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("runtime", "bundle", "output"):
        parser.add_argument("--" + arg, type=Path, required=True)
    parser.add_argument("--local-only", action="store_true")
    args = parser.parse_args()
    verify(args.runtime.resolve(), args.bundle.resolve(), args.output.resolve(), args.local_only)
