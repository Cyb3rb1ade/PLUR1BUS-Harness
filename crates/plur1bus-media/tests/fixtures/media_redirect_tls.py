"""Run the ignored Rust acceptance test in a disposable Linux guest with
192.0.2.18 on its loopback interface. Usage: python3 media_redirect_tls.py TEST_BINARY.
Only the child test process trusts the ephemeral certificate authority.
"""
import http.server
import os
from pathlib import Path
import ssl
import subprocess
import sys
import tempfile
import threading


def openssl(directory, *args):
    subprocess.run(["openssl", *args], cwd=directory, check=True, capture_output=True)


def main(binary):
    address = "192.0.2.18"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        openssl(root, "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                "-days", "1", "-subj", "/CN=Media fixture CA", "-keyout", "ca.key",
                "-addext", "basicConstraints=critical,CA:TRUE", "-out", "ca.pem")
        openssl(root, "req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=media",
                "-keyout", "peer.key", "-out", "peer.csr")
        (root / "extensions").write_text(
            f"basicConstraints=CA:FALSE\nsubjectAltName=IP:{address}\nextendedKeyUsage=serverAuth\n")
        openssl(root, "x509", "-req", "-in", "peer.csr", "-CA", "ca.pem",
                "-CAkey", "ca.key", "-CAcreateserial", "-days", "1",
                "-extfile", "extensions", "-out", "peer.pem")
        receipt = root / "receipt"

        requests = []
        class Source(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append(self.path)
                prefix, sep, port = self.path.rpartition("/")
                if (not sep or prefix != "/output" or not port.isdecimal()
                        or not 0 < int(port) <= 65535
                        or self.headers.get("Authorization") != "Bearer fixture-only"):
                    self.send_error(400)
                    return
                receipt.write_text("bearer received")
                self.send_response(302)
                self.send_header("Location", f"https://{address}:{port}/artifact")
                self.send_header("Content-Length", "0")
                self.end_headers()

            def log_message(self, *args):
                pass

        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(root / "peer.pem", root / "peer.key")
        with http.server.HTTPServer((address, 0), Source) as server:
            server.socket = context.wrap_socket(server.socket, server_side=True)
            thread = threading.Thread(target=server.serve_forever)
            thread.start()
            try:
                subprocess.run([binary, "--ignored", "--exact",
                                "authenticated_https_redirect_leaves_the_second_origin_untouched"],
                               env={**os.environ, "SSL_CERT_FILE": str(root / "ca.pem"),
                                    "MEDIA_FIXTURE_PORT": str(server.server_port),
                                    "MEDIA_FIXTURE_RECEIPT": str(receipt)},
                               timeout=10, check=True)
                if len(requests) != 1:
                    raise RuntimeError("expected exactly one request at the provider")
                if not receipt.is_file():
                    raise RuntimeError("the selected test did not receive a fixture credential")
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main(sys.argv[1])
