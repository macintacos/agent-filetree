# Mapping-rule oracle for OpenCode events → Activity; regenerate the golden with: jq -n -c -f tests/oracle/opencode-activity.jq tests/fixtures/opencode/s1-events.jsonl > tests/fixtures/opencode/s1-activity.jsonl
def resolve($dir): if startswith("/") then . else $dir + "/" + . end;
def header:
  ltrimstr(" ") | sub("\\s+$"; "")
  | capture("^\\*\\*\\* (?<op>Add File|Delete File|Update File|Move to): (?<path>.*)$")
  | .path |= sub("^\\s+"; "") ;
def patch_paths($dir):
  [ (.patchText // "") | split("\n")[] | header | .path | resolve($dir) ];
def moves($dir):
  [ (.patchText // "") | split("\n") | map([header][0]) | . as $h | range(0; length - 1)
    | select($h[.].op == "Update File" and $h[. + 1].op == "Move to")
    | { from: ($h[.].path | resolve($dir)), to: ($h[. + 1].path | resolve($dir)) } ];
def kind($tool; $input):
  if $tool == "read" then "read"
  elif $tool == "write" or $tool == "edit" or $tool == "patch" then "write"
  elif $tool == "grep" or $tool == "glob" then "search"
  elif $tool == "shell" then (if (($input.command // "") | split(" ") | map(select(. != "")) | .[0]) == "git" then "git" else "shell" end)
  else "other" end;
def input_paths($tool; $input; $dir):
  if $tool == "read" or $tool == "write" or $tool == "edit" then [ $input.path | select(type == "string") | resolve($dir) ]
  elif $tool == "patch" then ($input | patch_paths($dir))
  else [] end;
def text: [ .content[]? | .text // empty ] | join("\n") | split("\n");
def found_paths($tool):
  if $tool == "grep" then [ text[] | select(test("^\\S") and endswith(":")) | rtrimstr(":") | select(startswith("/")) ]
  elif $tool == "glob" then [ text[] | select(startswith("/")) ]
  else null end;
def activity($s; $c; $phase; $at; $paths):
  { agent: "opencode", sessionId: $c.sid, rootSessionId: $s.root }
  + (if $s.parent then { parentSessionId: $s.parent } else {} end)
  + { callId: $c.id, tool: $c.tool, kind: kind($c.tool; $c.input), paths: $paths, phase: $phase, at: $at, location: $s.dir }
  + (if $c.tool == "shell" and ($c.input.command | type) == "string" then { commands: [ $c.input.command ] } else {} end);

reduce inputs as $e ({ sessions: {}, calls: {}, out: [] };
  if ($e | type) != "object" then . else
  (if ($e.data | type) == "object" then $e.data else {} end) as $d
  | ($d.sessionID) as $sid
  | (if $sid and (.sessions[$sid] | not) and $e.location.directory
     then .sessions[$sid] = { root: $sid, parent: null, dir: $e.location.directory } else . end)
  | if $e.type == "session.created" then
      ((if $d.parentID then .sessions[$d.parentID].root else null end) // $d.parentID // $sid) as $root
      | .sessions[$sid] = { root: $root, parent: $d.parentID, dir: ($d.location.directory // $e.location.directory) }
    elif $e.type == "session.moved" then
      .sessions[$sid] = ((.sessions[$sid] // { root: $sid, parent: null }) + { dir: $d.location.directory })
    elif $e.type == "session.tool.input.started" then
      .calls[$d.id] = { id: $d.id, sid: $sid, tool: $d.name, input: null }
    elif $e.type == "session.tool.called" and .calls[$d.id] then
      .calls[$d.id].input = $d.input
      | .calls[$d.id] as $c | .sessions[$c.sid] as $s
      | if $s.dir == null then . else .out += [ activity($s; $c; "started"; $e.created; input_paths($c.tool; $c.input; $s.dir)) ] end
    elif $e.type == "session.tool.success" and .calls[$d.id] then
      .calls[$d.id] as $c | .sessions[$c.sid] as $s
      | .calls |= del(.[$d.id])
      | if $s.dir == null then . elif $c.tool == "patch" and (($d.metadata.files // []) | length) > 0 then
          ($c.input | moves($s.dir)) as $mv
          | .out += [ $d.metadata.files[] | (.file | resolve($s.dir)) as $f
              | ([ $mv[] | select(.to == $f) ] | first) as $m
              | activity($s; $c; "succeeded"; $e.created; if $m then [ $m.from, $m.to ] else [ $f ] end)
                + { writeKind: (if $m then "moved" else { added: "created", deleted: "deleted", modified: "modified" }[.status // ""] end) }
              | if .writeKind == null then del(.writeKind) else . end ]
        else
          .out += [ activity($s; $c; "succeeded"; $e.created; ($d | found_paths($c.tool)) // input_paths($c.tool; $c.input; $s.dir)) ]
        end
    elif $e.type == "session.tool.failed" and .calls[$d.id] then
      .calls[$d.id] as $c | .sessions[$c.sid] as $s
      | .calls |= del(.[$d.id])
      | if $s.dir == null then . elif $d.error.type == "permission.rejected"
        then .out += [ activity($s; $c; "denied"; $e.created; input_paths($c.tool; $c.input; $s.dir)) + { reason: $d.error.message } ]
        else .out += [ activity($s; $c; "failed"; $e.created; input_paths($c.tool; $c.input; $s.dir)) + { error: $d.error.message } ]
        end
    else . end end)
| .out[]
