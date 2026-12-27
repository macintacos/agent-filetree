# Mapping-rule oracle for OpenCode events → Activity; regenerate the golden with: jq -n -c -f tests/oracle/opencode-activity.jq tests/fixtures/opencode/s1-events.jsonl > tests/fixtures/opencode/s1-activity.jsonl
# Quoting, directory tracking, writes, git actions and a search root's `.`, `..` and trailing-`/` folding are pinned by crates/agent-filetree/tests/it/shell.rs and adapter.rs, not mirrored here.
def resolve($dir): if startswith("/") then . else $dir + "/" + . end;
def sub_commands:
  if test("[^-A-Za-z0-9_./=:@%+, \t\n&|;]") or test("(^|[^&])&([^&]|$)")
     or test("(^|[;&|\n])\\s*(if|then|elif|else|fi|for|while|until|do|done|case|esac|select|function)\\b")
  then error("oracle cannot split a quoted command: \(.)")
  else [ splits("&&|\\|\\||;|\\||\n") | sub("^\\s+"; "") | sub("\\s+$"; "") | select(. != "") ] end;
def runs_git: split(" ") | map(select(. != "" and (test("^[A-Za-z_][A-Za-z0-9_]*=") | not))) | .[0] | . == "git" or . == "gh";
def header:
  ltrimstr(" ") | sub("\\s+$"; "")
  | capture("^\\*\\*\\* (?<op>Add File|Delete File|Update File|Move to): (?<path>.*)$")
  | .path |= sub("^\\s+"; "") ;
def patch_paths($dir):
  [ (.patchText // "") | split("\n")[] | header | .path | resolve($dir) ];
def moves($dir):
  [ (.patchText // "") | split("\n") | map([header][0]) | . as $headers | range(0; length - 1)
    | select($headers[.].op == "Update File" and $headers[. + 1].op == "Move to")
    | { from: ($headers[.].path | resolve($dir)), to: ($headers[. + 1].path | resolve($dir)) } ];
def kind($tool; $input):
  if $tool == "read" then "read"
  elif $tool == "write" or $tool == "edit" or $tool == "patch" then "write"
  elif $tool == "grep" or $tool == "glob" then "search"
  elif $tool == "shell" then (if any(($input.command // "") | sub_commands[]; runs_git) then "git" else "shell" end)
  else "other" end;
def input_paths($tool; $input; $dir):
  if $tool == "read" or $tool == "write" or $tool == "edit" then [ $input.path | select(type == "string") | resolve($dir) ]
  elif $tool == "patch" then ($input | patch_paths($dir))
  elif $tool == "grep" or $tool == "glob" then [ ($input.path | select(type == "string" and . != "") | resolve($dir)) // $dir ]
  else [] end;
def text: [ .content[]? | .text // empty ] | join("\n") | split("\n");
def found_paths($tool):
  if $tool == "grep" then [ text[] | select(test("^\\S") and endswith(":")) | rtrimstr(":") | select(startswith("/")) ]
  elif $tool == "glob" then [ text[] | select(startswith("/")) ]
  else null end;
def activity($session; $call; $phase; $at; $paths):
  { agent: "opencode", sessionId: $call.sid, rootSessionId: $session.root }
  + (if $session.parent then { parentSessionId: $session.parent } else {} end)
  + { callId: $call.id, tool: $call.tool, kind: kind($call.tool; $call.input), paths: $paths, phase: $phase, at: $at,
      location: (if $call.tool == "shell" then (($call.input.workdir | select(type == "string" and . != "") | resolve($session.dir)) // $session.dir) else $session.dir end) }
  + (if $call.tool == "shell" and ($call.input.command | type) == "string" then { commands: ($call.input.command | sub_commands) } else {} end);

reduce inputs as $event ({ sessions: {}, calls: {}, out: [] };
  if ($event | type) != "object" then . else
  (if ($event.data | type) == "object" then $event.data else {} end) as $data
  | ($data.sessionID) as $sid
  | (if $sid and (.sessions[$sid] | not) and $event.location.directory
     then .sessions[$sid] = { root: $sid, parent: null, dir: $event.location.directory } else . end)
  | if $event.type == "session.created" then
      ((if $data.parentID then .sessions[$data.parentID].root else null end) // $data.parentID // $sid) as $root
      | .sessions[$sid] = { root: $root, parent: $data.parentID, dir: ($data.location.directory // $event.location.directory) }
    elif $event.type == "session.moved" then
      .sessions[$sid] = ((.sessions[$sid] // { root: $sid, parent: null }) + { dir: $data.location.directory })
    elif $event.type == "session.tool.input.started" then
      .calls[$data.id] = { id: $data.id, sid: $sid, tool: $data.name, input: null }
    elif $event.type == "session.tool.called" and .calls[$data.id] then
      .calls[$data.id].input = $data.input
      | .calls[$data.id] as $call | .sessions[$call.sid] as $session
      | if $session.dir == null then . else .out += [ activity($session; $call; "started"; $event.created; input_paths($call.tool; $call.input; $session.dir)) ] end
    elif $event.type == "session.tool.success" and .calls[$data.id] then
      .calls[$data.id] as $call | .sessions[$call.sid] as $session
      | .calls |= del(.[$data.id])
      | if $session.dir == null then . elif $call.tool == "patch" and (($data.metadata.files // []) | length) > 0 then
          ($call.input | moves($session.dir)) as $moves
          | .out += [ $data.metadata.files[] | (.file | resolve($session.dir)) as $file
              | ([ $moves[] | select(.to == $file) ] | first) as $move
              | activity($session; $call; "succeeded"; $event.created; if $move then [ $move.from, $move.to ] else [ $file ] end)
                + { writeKind: (if $move then "moved" else { added: "created", deleted: "deleted", modified: "modified" }[.status // ""] end) }
              | if .writeKind == null then del(.writeKind) else . end ]
        else
          .out += [ activity($session; $call; "succeeded"; $event.created; ($data | found_paths($call.tool)) // input_paths($call.tool; $call.input; $session.dir)) ]
        end
    elif $event.type == "session.tool.failed" and .calls[$data.id] then
      .calls[$data.id] as $call | .sessions[$call.sid] as $session
      | .calls |= del(.[$data.id])
      | if $session.dir == null then . elif $data.error.type == "permission.rejected"
        then .out += [ activity($session; $call; "denied"; $event.created; input_paths($call.tool; $call.input; $session.dir)) + { reason: $data.error.message } ]
        else .out += [ activity($session; $call; "failed"; $event.created; input_paths($call.tool; $call.input; $session.dir)) + { error: $data.error.message } ]
        end
    else . end end)
| .out[]
