# Backfill-route oracle: the session routes OpenCode would answer for s1, holding only the fields the companion reads and only calls that reached `called` (streaming parts are covered by inline tests); regenerate with: jq -n -c -f tests/oracle/opencode-backfill.jq tests/fixtures/opencode/s1-events.jsonl > tests/fixtures/opencode/s1-backfill.jsonl
def info: { id: .data.sessionID } + (if .data.parentID then { parentID: .data.parentID } else {} end) + { location: { directory: .data.location.directory } };
def part($events):
  . as $started
  | first($events[] | select(.type == "session.tool.called" and .data.id == $started.data.id)) as $called
  | [ $events[] | select((.type == "session.tool.success" or .type == "session.tool.failed") and .data.id == $started.data.id) ][0] as $end
  | {
      type: "tool",
      id: $started.data.id,
      name: $started.data.name,
      state: (
        if $end == null then { status: "running", input: $called.data.input, metadata: {} }
        elif $end.type == "session.tool.success" then { status: "completed", input: $called.data.input, content: $end.data.content, metadata: $end.data.metadata }
        else { status: "error", input: $called.data.input, error: $end.data.error } end
      ),
      time: ({ created: $started.created, ran: $called.created } + (if $end == null then {} else { completed: $end.created } end))
    };
def messages($events; $id):
  [ $events[] | select(.type == "session.tool.input.started" and .data.sessionID == $id) | { msg: .data.assistantMessageID, part: part($events) } ]
  | group_by(.msg)
  | map({ id: .[0].msg, type: "assistant", content: (map(.part) | sort_by(.time.created)) } | .time = { created: (.content | map(.time.created) | min) })
  | sort_by(.time.created) | reverse;
[ inputs ] as $events
| [ $events[] | select(.type == "session.created") ] as $sessions
| [ $sessions[]
    | .data.sessionID as $id
    | { path: "/api/session/\($id)", body: { data: info } },
      { path: "/api/session?parentID=\($id)", body: { data: [ $sessions[] | select(.data.parentID == $id) | info ], cursor: {} } },
      { path: "/api/session/\($id)/message?type=assistant&order=desc&limit=200", body: { data: messages($events; $id), cursor: {} } }
  ]
| sort_by(.path)[]
