import http.server, socketserver, os, sys
os.chdir('/tmp/exttest')
class H(http.server.SimpleHTTPRequestHandler):
    def do_POST(self):
        if self.path == '/upload':
            length = int(self.headers['Content-Length'])
            body = self.rfile.read(length)
            # strip multipart framing crudely: webm payload between the blank line and trailing boundary
            start = body.find(b'\r\n\r\n') + 4
            end = body.rfind(b'------')
            open('/tmp/exttest/recording.webm', 'wb').write(body[start:end])
            self.send_response(200); self.end_headers()
        else:
            self.send_response(404); self.end_headers()
    def log_message(self, *a): pass
socketserver.TCPServer.allow_reuse_address = True
with socketserver.TCPServer(('127.0.0.1', 8799), H) as s:
    print('serving :8799', flush=True)
    s.serve_forever()
