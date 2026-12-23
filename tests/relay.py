import json, socket, ssl, struct, sys, time

port = int(sys.argv[1])
trust = ssl.create_default_context(cafile=sys.argv[2])
lines = []


def dial(source, version=None):
    context = trust
    if version:
        context = ssl.create_default_context(cafile=sys.argv[2])
        context.minimum_version = context.maximum_version = version
    raw = socket.create_connection(("127.0.0.1", port), 5, (source, 0))
    line = context.wrap_socket(raw, server_hostname="localhost")
    lines.append(line)
    return line


def say(line, request):
    body = json.dumps(request).encode()
    line.sendall(struct.pack(">I", len(body)) + body)


def exactly(line, size):
    data = b""
    while len(data) < size:
        more = line.recv(size - len(data))
        if not more:
            raise EOFError
        data += more
    return data


def hear(line):
    return json.loads(exactly(line, struct.unpack(">I", exactly(line, 4))[0]))


def host(source, number, version=None):
    line = dial(source, version)
    say(line, {"Host": {"version": 1, "room": None, "secret": f"{number:032x}"}})
    return line, hear(line)


def check(what, ok):
    print(("ok " if ok else "FAILED ") + what)
    if not ok:
        raise SystemExit(1)


for _ in range(50):
    try:
        dial("127.0.0.1").close()
        break
    except OSError:
        time.sleep(0.1)
control, reply = host("127.0.0.2", 1)
room = reply["Hosting"]["room"]
guest = dial("127.0.0.3")
say(guest, {"Join": {"version": 1, "room": room}})
ticket = hear(control)["Incoming"]["ticket"]
data = dial("127.0.0.2")
say(data, {"Accept": {"version": 1, "room": room, "secret": f"{1:032x}", "ticket": ticket}})
check("a guest and a host are paired over TLS", hear(data) == hear(guest) == "Paired")
sent = bytes(range(256)) * 200
guest.sendall(sent)
check("bytes cross unchanged", exactly(data, len(sent)) == sent)
more = [host("127.0.0.2", n)[1] for n in range(2, 10)]
check("an address opens eight rooms and no more", [("Hosting" in r) if isinstance(r, dict) else False for r in more] == [True] * 7 + [False])
check("another address still opens one", "Hosting" in host("127.0.0.4", 20)[1])
check("TLS 1.2 clients are served", "Hosting" in host("127.0.0.5", 21, ssl.TLSVersion.TLSv1_2)[1])
