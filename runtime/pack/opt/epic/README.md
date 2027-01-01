# Epic

Coordinate work across sessions. In `:epics`, press `r` to reply, `gd` to visit the source and `Enter` to open evidence or a linked PR.

## Commands

- `:epic <goal>` Start a new epic
- `:epic` Use the current conversation
- `:epics` View tasks and notes or list your epics

Start a new chat after enabling Epic to use its tools. When an agent calls `start_epic`, Naive opens the epic panel beside the conversation without taking focus (controlled via `naive.display.register` with `origin == "agent"`).
