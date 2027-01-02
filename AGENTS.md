# AGENTS.md — lemonfiber-plugins/ombi

> **Start at the roadmap and board on [lemonfiber.app](https://lemonfiber.app),
> rendered from the report of where every unreleased version stands. Then the
> rules** every repository shares:
> [working in the repositories](https://github.com/lemonfiber/spec/blob/main/50-governance/working-in-the-repositories.md)
> and [the rules for agents](https://github.com/lemonfiber/spec/blob/main/50-governance/ai-contributors.md).
> This file holds only what is true of this repository.

## What this repo is

Ombi as a first-party lemonfiber plugin, the substitute that proves `request.intake`
in Seerr's stead: `plugin.toml` and the adapter that speaks the `request.intake@1`
contract in front of Ombi. The adapter is the Rust crate at the root, built on
`lemonfiber-adapter-kit` from the core at the commit `Cargo.toml` pins, into the image
the `Dockerfile` builds. `release.yml` publishes that image from every commit on `main`
and from the train's tag.

## The rules you cannot break

- **The plugin id is the service's id** (`ARCH-R266`).
- **The adapter's own account is nobody's.** It makes Ombi's first run for the local
  administrator `lemonfiber` and keeps that password owner-only in its configuration
  directory; nothing else signs in as it.
- **Ombi's Jellyfin import is off at rest**, every Jellyfin account barred from it. It
  is on only while it brings in the accounts lemonfiber names, and off again whatever
  that run came to; a member is taken away only once that is written.
- **Every account the import makes may ask for films and series.** The import runs with
  `RequestMovie` and `RequestTv` among Ombi's default roles, and Ombi's own default roles
  are written back with the import off. Ombi approves every ask the adapter files on a
  member's behalf, because it judges the administrator filing it.
- **A request is a member's only where an account Ombi imported from Jellyfin asked**,
  read by that account's id, never by its name.
- **A series' request is its season request's id plus 2^32**, a film's its own id.
- **A request Ombi saved and never sent is sent by Ombi's own sender**, which looks at what
  Radarr or Sonarr holds first. It is sent in the name it was made in, only where it stands
  approved, and never where Ombi's own queue holds it, which Ombi sends again every day.
- **An approved film is never sent where its approval holds no date**: Ombi dates it just
  before it sends. An approved series says nothing of the kind, so the season requests
  whose sending failed are kept in `unsent-seasons.json`.
- **A title never sent stands as `unknown`**, so the core asks for it again, which sends it.
- **An ask Ombi left unanswered is not sent again**: Ombi may still be at it.
- **Every operation is answered within `ANSWERED_WITHIN`**, short of the deadline the
  contract gives it (`ARCH-R203`). One not finished by then is refused as Ombi not
  answering and runs on to its end, so a refused change may still take effect.
- **Operations that change Ombi run one at a time**, each named in `CHANGING`. One
  refused while it waits its turn never runs. A new operation is named in `CHANGING` or
  among the readers its test lists.
- **An import brings in only accounts Ombi does not hold.** It writes every held account
  it is let through and ends whole where a read of the database meets that write, so held
  accounts are barred from it, and nothing is imported where none is missing. Only an
  account it made is given the roles to ask; one held before is given none.
- **An account the import made is let ask before the import is asked for again, refused or
  closed.** One left without its roles because the adapter stopped or Ombi stopped
  answering in between is let ask by its operator, who gives it `RequestMovie` and
  `RequestTv` in Ombi.
- **An import is asked for again while an account is missing**, within what
  `ANSWERED_WITHIN` leaves for closing it. Ombi starts none beside one still running, and
  each look for the accounts leaves it a second alone first.
- **The import is closed on what Ombi holds then**: read again, with only the import,
  who it bars and the roles the adapter added for it changed.
- **The Jellyfin password is used once**, to mint the key Ombi holds there, and never
  kept.
- **Every service declares `reaches` and `asks_for`** (`ARCH-R270`).
- **No Python here.** The reader is spec's `first-party-plugin` workflow's.
- **No `unwrap`, `expect`, `panic` or indexing** outside tests. The lints in
  `Cargo.toml` are the core's.
- **The core's crates move with the train.** The `rev` in `Cargo.toml` is the core
  commit `targets.toml` names, the same for every `lemonfiber-*` crate.
- **Moving Ombi's digest** means recording every response again against the new
  image.
