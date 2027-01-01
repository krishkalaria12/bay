"""Open a loopback page in a running Bay and wait for a visible renderer."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import secrets
import subprocess
import sys
import threading


def check_page(launch, timeout=45):
    path = '/' + secrets.token_hex(16)
    loaded = threading.Event()
    rendered = threading.Event()

    class Page(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            if self.path != path:
                self.send_error(404)
                return
            loaded.set()
            self.send_response(200)
            self.send_header('Content-Type', 'text/html')
            self.end_headers()
            self.wfile.write(b"""<!doctype html><title>Bay test</title><p>Bay is ready</p>
                <script>
                requestAnimationFrame(() => requestAnimationFrame(() => {
                    if (!document.hidden && document.querySelector('p').getBoundingClientRect().height > 0)
                        fetch(location.pathname + '/ready', {method: 'POST'});
                }));
                </script>""")

        def do_POST(self):
            if self.path != path + '/ready' or not loaded.is_set():
                self.send_error(404)
                return
            self.send_response(204)
            self.end_headers()
            rendered.set()

    with ThreadingHTTPServer(('127.0.0.1', 0), Page) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            launch(f'http://127.0.0.1:{server.server_port}{path}')
            if not rendered.wait(timeout):
                if not loaded.is_set():
                    raise TimeoutError('Bay never requested the test page')
                raise TimeoutError('Bay fetched the page but its visible renderer never answered')
        finally:
            server.shutdown()
            thread.join()


if __name__ == '__main__':
    # A second activation hands the URL to the running instance and exits.
    check_page(lambda url: subprocess.run([*sys.argv[1:], url], check=True, timeout=30))
