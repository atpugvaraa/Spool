# Pending architecture

Decisions that shape Spool's architecture but are not finished work. Each entry
says what is being built now, what the better long-term design is, and what would
have to change for the two to meet. Read this before replacing any of them.

---

## 1. The control socket

**What exists.** The control channel's model is ported and mounted: a request
line is parsed, `ui.inspect` answers from the live state, `ui.input` queues its
batch, and the queued input is played each frame. What is missing is only the
socket listener. The agreed first design:

- one OS thread owns a blocking `std::net::TcpListener`;
- each accepted connection is read on that thread (or one thread per
  connection);
- parsed request lines are sent into the existing `ControlChannel` queue
  through a channel;
- replies come back through the channel's outbox, written by the same thread;
- the GPUI frame loop never blocks: it drains the queue once per frame,
  exactly as it does now.

**Why this is the right first design.** The GPUI event loop is single-threaded
and must stay responsive; sockets are blocking; a thread plus a bounded channel
is the smallest correct bridge between the two. It adds no dependency, it is
easy to reason about, and it is easy to shut down (close the listener, join the
thread).

**The better long-term design.** An async runtime on the socket thread
(`smol`/`tokio`, or a non-blocking listener driven by a poll loop) once Spool
needs more than one connection, streaming input, or cancellation mid-request.
At that point the thread-per-connection model costs threads and the blocking
reads cannot be interrupted. The boundary that should not change: the UI thread
only ever sees a queue of already-parsed requests and an outbox of replies.

**What would have to change.** `ControlChannel` would gain a sender/receiver
pair instead of direct calls, and the shell's drain would stay identical. The
model's tests are written against the queue, so they would not move.

---

## 2. Updating the app

**What exists.** `updates_ui` is ported as a UI shell. The backend is *not*
`craft-update` - that crate is not a dependency and will not become one.

**The decision.** Spool uses its own updating strategy. The UI shell talks to a
seam (check / download / install states) that a Spool-owned backend fills.
What that backend is - signed release manifests from Spool's own site, the
macOS app bundle replaced and relaunched, a package feed - is undecided; the
seam is what keeps the UI honest until it is.

---

## 3. Libraries, online

**What exists.** Nothing: `lamine.yaml` has no libraries section, and the
reference reads published libraries from a server.

**The decision.** Spool will manage libraries online instead of inventing a
local concept:

- **Supabase** stores the published libraries (their collections, modes,
  variables, and metadata) and handles accounts;
- the **Spool website** (Vercel deployment) hosts the public library pages;
- a **Next.js API route** on that deployment is the one endpoint the app calls
  to list and fetch libraries;
- the app treats a library as read-only published data, exactly as the
  reference does: variables can be extended from it, aliased to it, and shown
  in pickers, but never edited.

**Why an API in front of Supabase.** The desktop app should not hold Supabase
keys or talk to the database directly: the API route is where authorization,
rate limiting, and shaping live, and it can change the storage underneath
without shipping a new app.

**What has to be decided next.** The API's shape (list / one library / by
version), authentication (anonymous read, signed-in publish), caching and
offline behaviour, and how a fetched library is identified in the document
(by id and version, so an alias stays meaningful).

**What would have to change.** `VariablesModel` gains library collections
beside the file's own; the usage chart gets its host (a library's detail
view); the variables picker gains library groups. The `lamine.yaml` schema is
untouched: libraries are not Spool-specific document facts, they are fetched
data.
