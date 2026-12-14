# Kapelle: secret requests

Date: 2026-12-14 · Status: approved (proposed in conversation; the user said to do it)

## Intent

Agents sometimes need a password or a token to go on: sudo, ssh to a box
that takes no key, a Home Assistant or router login. Today the user's only
way is to paste it into the chat, where it stays in the history, goes to
the model provider, and is handed to every later session. In T3 Code the
user answered 22 such requests (all passwords and tokens; T3 wrote each to
a private file and gave the agent only its path), and agents used them
well: `SSH_ASKPASS` with a script that reads the file, `sshpass -f`, a
Python script reading it. Kapelle should do the same: the value goes from
the user to a file the agent's commands can read, and never into the
conversation.

## Goals

- **A tool for every agent.** `request_secret` on Kapelle's `kapelle` MCP
  server, offered to every thread (Claude, Codex, Antigravity; local and
  PC projects), like the task tools. Input: `label` (what it is, e.g.
  "sudo password for m.polito"), `reason` (why it's needed), optional
  `placeholder` (a hint for the field). It waits for the user's answer.
- **A card in the chat.** While the call waits, a card above the
  composer (where running tasks are listed) shows the label, the reason, a
  password field (hidden, with the placeholder), **Give** and **Refuse**;
  the agent's tool row stays an ordinary row and ends as "Given" or
  "Refused". While it waits, the thread counts
  as waiting for the user (the sidebar's waiting state, and a "Waiting for
  you" notification whose body is "Asks for a secret: <label>").
- **The value never enters the conversation.** It goes into a file only
  the user can read (mode 0600, in a 0700 folder) under the instance's
  runtime folder, `$XDG_RUNTIME_DIR/kapelle/<data>/secrets/` — memory,
  not disk. (Changed in review from a folder all instances shared.) The tool's
  result gives the agent the file's path and how to use it without
  printing it (`sshpass -f <path>`, `SSH_ASKPASS` with a script that
  `cat`s it, `sudo -S < <path>`, reading it from a script), and says not
  to print or copy the value. Nothing of it goes into the database, the
  logs, the chat, or the history handed to a new session; the card
  records only "Given" or "Refused".
- **Projects on another machine.** There the agent's commands run on the
  PC, so the file is written on the PC, under the runtime folder of the
  PC's service, through the link, and the path
  given is the PC's.
- **Refused or stopped.** Refuse answers the agent "The user refused to
  give <label>." Stopping the turn, or the call being cancelled, takes the
  card away as unanswered.
- **The file's life.** Deleted when its thread settles or is deleted, and
  when Kapelle quits (the PC's service deletes the PC's when its thread is
  told to, and at its own exit). The runtime folder is wiped at logout
  anyway.
- **Agents are told to use it.** The prompt that tells agents about
  Kapelle's tools (`TASKS_PROMPT`) says to call `request_secret` for a
  password or token instead of asking the user to paste it.
- **No memory of secrets.** Each request is asked anew; Kapelle never
  stores a value to reuse.

## Non-goals

- Remembering secrets (KWallet, Secret Service). Possible later.
- Secrets given as environment variables of the agent's process: the
  process is already running when the request comes.
- Hiding a secret the agent prints anyway: the tool's text asks it not to;
  Kapelle doesn't scrub output.

## Approaches

1. **A Kapelle tool that waits, answered by the service** (like
   `task_wait`): the call blocks until Give or Refuse. Kapelle already
   gives Claude Code an hour per MCP call (`MCP_TOOL_TIMEOUT`) and Codex
   1900 s (`tool_timeout_sec`); the call is answered "No answer yet" at
   30 minutes, under both.
   **Chosen** (my call): it's what agents used in T3 and it fits the task
   tools' path through the service.
2. A tool that returns at once and tells the path later as a note (the
   way a task's end is told). Never cut off by a timeout, but the agent
   has to end its turn and be woken, which agents handle less reliably
   than a call that answers. Rejected.
3. Asking in the chat (the agent writes "please paste the password").
   What happens today. Rejected: the value lands in the history.

## How it's built (decided)

- **No new kind of chat item and no database change.** The pending
  requests live in the service's memory, by thread, and reach the window
  as their own event for the open thread (as running tasks do); the card
  is drawn from that, so nothing has to match Kapelle's call to the
  agent's tool row (each provider names it differently). The agent's row
  is an ordinary tool call whose output is "Given" / "Refused" / "No
  answer"; an older Kapelle shows it the same way.
- **Waiting at most 30 minutes**, as `task_wait` does (under Codex's
  1900 s and Claude Code's hour): then the card goes and the agent is
  answered "No answer yet; ask again when you need it."
- **The value travels only from the window to the service to the file.**
  `Command::GiveSecret { thread, item, value }` and
  `Command::RefuseSecret { thread, item }`. The value is never logged
  (`Debug` of the command redacts it) and is dropped once written.
- **On the PC** a new request on the link writes the file and answers its
  path. A PC Kapelle older than this one skips the request it doesn't
  know: the call then fails after the link's question deadline with "The
  Kapelle on <machine> is too old to take a secret; update it." (as 0.7.4
  did for jobs, the PC's Kapelle needs this version too).

## Left to the builder

- The exact wording of the tool's description and result text, within
  the goals above (path; how to use it; don't print it).
- The file's name (random, not the label).
- How the card looks within the chat's existing styles (it should read
  like a question card).
