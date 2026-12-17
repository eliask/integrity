"""Child process for a cross-process application: argv = socket fd, app spec."""
import json, socket, sys
import ablate
from link import enc, dec

s = socket.socket(fileno=int(sys.argv[1]))
app = ablate.make(json.loads(sys.argv[2]))
app.emit = lambda m: s.send(enc(m))
while not app.dead:
    d = s.recv(1 << 20)
    if not d:
        break
    app.handle(dec(d))
