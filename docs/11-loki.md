# Loki: branches for designs

Status, 2026-12-23: steps 1 to 3 are built (`crates/spool-loki`, `spool-cli loki`,
`app/src/shell/loki.rs`). Grafting works in the app, where it is called merging, and not yet from
the command line. docs/01–03 still govern.

Loki is Spool's version control. A designer grows as many branches of a project as they like, looks
at them side by side, keeps the ones that work and prunes the rest. The names come from Yggdrasil:
the project is the tree.

## What exists today

The engine already has branches, versions, a visual compare and a three-way merge, and the app has
panels for them. They only last in `.figcraft` files. A `.spool` project is a folder of HTML, CSS
and `lamine.yaml`, and saving it has nowhere to put a branch. Until Loki lands, a branch made in a
project survives only as a recovery copy (`app/src/recovery.rs`).

So the missing piece is where branches live, not how to make or merge them.

## Words

| Word | Meaning |
|---|---|
| Branch | A named line of work. The first one is `trunk`. |
| Save point | The project as it was at one moment: name, time, who made it, and why. |
| Graft | Bring one branch's changes into another. Git calls it merge. |
| Prune | Put a branch away. It leaves the tree view and keeps all its save points. |
| Regrow | Bring a pruned branch back. |

## Rules

1. **Loki never loses work.** Pruning hides. Switching branches first makes a save point of what is
   there.
2. **The source stays the truth.** A save point holds the project's own files (HTML, CSS, SVG,
   assets, `lamine.yaml`), never the engine's document. That keeps docs/02 intact: every branch can
   be rebuilt from readable files.
3. **The folder always holds one ordinary project.** The files outside `.loki/` are the current
   branch, so a browser, an editor or git sees a normal project.
4. **Grafts work on layers, not lines.** Two people changing different layers of one HTML file do
   not conflict.
5. **Everything is a command**, so the app, `spool-cli` and agents do the same things.

## On disk

```text
MyProject.spool/
  lamine.yaml  pages/  styles/  assets/     the branch you are on
  .loki/
    objects/ab/cdef…    a file's bytes, compressed, named by their hash
    points/<hash>.json  files (path -> hash), parents, name, time, by whom, why
    tree.json           the branches, the one the folder holds, a switch under way
```

- A file that did not change between save points is stored once, so a new branch costs almost
  nothing.
- A save point is immutable and named by its hash. Only `tree.json` is ever rewritten, by one
  atomic rename and after everything it points to. A crash leaves the previous state.
- A switch replaces many files, so it is written into `tree.json` first and the next use of the
  project finishes it. Files edited in between go to a branch called `rescued`.
- `why` is one line of text today. The app can put the commands since the last save point there,
  which is the intent journal docs/03 asks for.
- Links, `.git` and Finder's files are not stored and stay where they are.
- A project can come from anyone, so paths in a save point must stay inside the project, and Loki
  never writes through a link.

Git is not underneath. It merges by line, which breaks HTML and `lamine.yaml`, and it makes a
designer learn an index, a HEAD and a detached one. The folder still works inside a git repository.

## Grafting

1. Find the newest save point both branches share.
2. Compile all three into engine documents with `spool-source`.
3. Plan with `figcraft_collab::merge::plan`, which already reports conflicts per layer and property.
4. Show each conflict as two pictures: keep this one or that one.
5. Write the result back through the normal project save, as a save point with two parents.

This depends on layer ids being the same on every branch. New layers need ids that cannot collide:
the engine already gives each branch its own id range, and Loki has to keep that range per branch.

## Agents

An agent works on a branch of its own. It can only change that branch, the person sees what it did
as pictures, then grafts all of it, some of it, or prunes it. This is how "the AI changes only what
I asked" becomes something you can check.

## From the command line

```sh
spool-cli loki save   MyProject.spool "Calm hero" --by Asha --why "less noise above the fold"
spool-cli loki branch MyProject.spool loud
spool-cli loki switch MyProject.spool loud
spool-cli loki status MyProject.spool
spool-cli loki prune  MyProject.spool loud
```

Without a name, a save point is called after what changed. `start` gives an agent a branch and a
work folder in `.loki/work/`; whatever it does there becomes save points by itself. `compare` and
`show` draw the designs as a PNG.

## Order of work

| Step | Done when |
|---|---|
| 1. ✅ `crates/spool-loki`: save points, branches, switch, prune, regrow, and the same in `spool-cli` | Switching between two branches gives back every file byte for byte, and killing it at any write loses nothing |
| 2. ✅ The app: save points and the branch list use Loki in projects | A branch made in a project is there after a restart |
| 3. ✅ Graft, in the app | Edits to different layers of one file graft without a question; the same property asks |
| 4. The tree view: every live branch as a picture, side by side | A designer can compare, prune and regrow without the command line |
| 5. Collaboration: share branches | Two people see the same tree |

Steps 1 and 2 fix a real loss of work, so they come first.

## Known limits

- An edit the source cannot hold is not in a save point either. Spool names those edits on save.
- `.loki/` grows until something removes old objects. That waits until sizes are measured.
- Projects with image layers do not open yet, so Loki cannot graft them. It can store them.

## Open question

Should there be a "delete forever" for pruned branches? This proposal has none.
