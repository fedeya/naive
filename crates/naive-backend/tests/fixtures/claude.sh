#!/bin/sh
# Answer like `claude -p --output-format stream-json`, without an account.
set -eu
session=11111111-2222-4333-8444-555555555555
last=""
for arg; do
  [ "$last" = --resume ] && session=$arg
  last=$arg
done
field() { value=${line#*'"'"$1"'":"'}; echo "${value%%\"*}"; }
echo "plain text is not a message"
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*)
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field request_id)"'","response":{"current_permission_mode":"plan","models":[{"value":"default","displayName":"Default"},{"value":"big","resolvedModel":"big-1","displayName":"Big","supportedEffortLevels":["low","high"]},{"value":"small","resolvedModel":"small-1","displayName":"Small"}]}}}' ;;
    *'"subtype":"get_settings"'*)
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field request_id)"'","response":{"effective":{},"applied":{"model":"big-1","effort":"high"}}}}' ;;
    *'"type":"user"'*)
      uuid=$(field uuid)
      echo '{"type":"command_lifecycle","command_uuid":"'"$uuid"'","state":"started","session_id":"'"$session"'"}'
      case "$line" in
        *crash*) echo "it broke" >&2; exit 3 ;;
        *hang*) trap '' TERM; sleep 60 ;;
      esac
      echo '{"type":"assistant","parent_tool_use_id":null,"message":{"id":"m","content":[{"type":"text","text":"in '"$PWD"'"}]}}'
      echo '{"type":"result","is_error":false,"result":"ok","user_message_uuid":"'"$uuid"'"}' ;;
  esac
done
