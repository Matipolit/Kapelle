# Kapelle: handing a thread's history to a new session

Date: 2026-11-26 · Status: approved

## Intent

A thread carries on by resuming its Claude Code session. When the
session is gone, the agent today starts with nothing ("Claude Code no
longer has this conversation…"). Sessions do go: Claude Code deletes
those untouched for `cleanupPeriodDays` (30 by default; the oldest on this
machine is from 22 Oct), a session is filed by its folder so a moved
folder loses it, and about 90 of T3's chats come with no session left.
With the thread's history handed over, the agent knows what was said and
done, and the user carries on as if nothing happened.

## Goals

- When a thread's agent starts without its old session (the session is
  missing, or the thread has history but no session), the first message
  to the new session carries the thread's history before the user's
  message.
- The chat shows only what the user typed; the history is for the agent.
- A notice says it happened: "Claude Code no longer had this
  conversation; Kapelle gave the agent the thread's history." (session
  missing) or "Kapelle gave the agent the thread's history." (no session
  to begin with).

## Non-goals

- Exactly what the old session held (tool outputs, reasoning). The
  history is a readable account, not a replay.
- Summarising it with a model.

## Anti-goals

- **Never send a secret the user didn't see.** Only what the thread
  shows goes in.
- **Never let the history crowd out the conversation.** It is cut to a
  budget, oldest first.

## Approaches

1. **The history as text in the new session's first message** — chosen
   by the user. No extra wait or model call; being in a message, it is
   kept in the new session and survives later resumes.
2. A summary from a separate one-off Claude run, then sent. Smaller, but
   a wait before every revival and detail lost. Rejected.
3. Writing a Claude Code session file and resuming it. Exactly what
   Claude would have seen, but Claude Code's internal, undocumented
   format, which breaks with its updates. Rejected.

## Design

- **When.** A session started without `--resume` for a thread with
  history owes it: the first `User` command sent on it is prefixed. The
  history is every top-level item before the thread's last user message
  (that message is the one being sent). A thread with none sends as
  today.
- **What goes in**, in order, from top-level items only (a subagent's own
  work stays out; its call is one line):
  - user message: `User:` and its text;
  - assistant message: `Claude:` and its text;
  - tool call: one line, a word for its kind and Kapelle's title of it:
    `- Ran: cargo test`, `- Read: src/main.rs`, `- Changed: src/main.rs`,
    `- Searched: fn main`, `- Web: <url or query>`, `- Subagent: <its
    description>`, `- Used: <tool>`; " (failed)" after it when it did;
  - question: the questions and the answers given;
  - approval: `- Asked to run <tool>: allowed / denied`;
  - reasoning, errors, notices and turn markers: left out.
- **The budget**: 400,000 bytes of history (about 100k tokens). Whole
  entries are dropped from the oldest until it fits, and "(Earlier parts
  of the thread are left out.)" says so. *(My call.)* An agent that cuts
  the end off a long message (`Adapter::message_bytes`; Antigravity keeps
  about 192,000 bytes) gets less: what leaves room for the user's message
  within its limit, as the end it would cut is the newest history and the
  message itself. *(Added 2026-12-14.)*
- **The wrapping**, ahead of the user's message:

  ```
  <thread-history>
  Claude Code no longer has this conversation, so Kapelle, the app the
  user talks to you in, gives you the thread's history: what the user
  and you said, and a line for each tool you used. Carry on from it.
  …
  </thread-history>

  <the user's message>
  ```
- **Where**: the service. `start_session` marks the new `Session` as owing
  the history when it doesn't resume; both places that send `User`
  (`deliver`, `session_missing`) go through one function that prefixes it
  once. The history is made from the store's items in `service`, as a
  pure function in its own module (`handover.rs`) so it is tested without
  a process.
- **The notice** replaces today's "no longer has this conversation" one
  when there was history to give; with none (an empty thread) the old
  notice stays.
