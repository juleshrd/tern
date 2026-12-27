import json
import socket
import sys
import time

port = int(sys.argv[1])
for attempt in range(90):
    try:
        connection = socket.create_connection(('127.0.0.1', port), timeout=1)
        break
    except OSError:
        if attempt == 89:
            raise
        time.sleep(1)
with connection:
    connection.settimeout(45)
    with connection.makefile('rwb') as stream:
        for command in sys.argv[2:]:
            optional = command.startswith('?')
            command = command.lstrip('?')
            stream.write((command + '\n').encode())
            stream.flush()
            reply = json.loads(stream.readline())
            if not reply['ok'] and optional:
                print(command, reply, file=sys.stderr)
            elif not reply['ok']:
                raise SystemExit(f'{command}: {reply}')
        print(json.dumps(reply))
