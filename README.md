# Ombi for lemonfiber

**Where the household asks for something to watch, in Seerr's stead.** This plugin adds
[Ombi](https://github.com/Ombi-app/Ombi) as the stack's request service. The bundle
neither ships nor offers it: you install it from this repository.

## How lemonfiber carries it

This repository holds Ombi's manifest and the adapter that speaks lemonfiber's
`request.intake` contract in front of it: a Rust crate built on the core's adapter kit,
into the image `ghcr.io/lemonfiber-plugins/ombi`, published from every commit on `main`
and from each tag the release train cuts.

The adapter makes Ombi's first run itself, for a local administrator `lemonfiber` that
nobody signs in as, under a password it keeps owner-only in its own configuration
directory. It sets the key lemonfiber minted as the one Ombi answers its API to, and
turns Ombi's analytics off. The household signs in through Jellyfin: the
administrator's password is used once to mint the key Ombi holds there and is never
kept. Ombi's Jellyfin import is off but while it brings in the accounts lemonfiber
names, every other Jellyfin account barred from it.

A series' request is numbered by its season request's id plus 2^32, so it never shares a
number with a film's. Quotas count over one day, seven or thirty, a series by its
episodes. What Ombi tells the household is the templates of its mobile notification
agent; the notices are its landing page's notice text, one to a line.

Ombi leaves the machine only through its egress, which carries it to
`api.themoviedb.org` and refuses every other host. Ombi holds no setting for a proxy, so
lemonfiber names that egress in the environment Ombi starts with, and the adapter keeps
the route it was handed. The adapter switches Ombi's updater off. Where somebody
switches it on in Ombi, the next seed switches it off again: it would fetch a newer Ombi
from GitHub and put it in the place of the one this plugin pins, and lemonfiber moves
Ombi's release by that pin. Ombi holds no switch for these fetches of its own, so
the egress is what refuses them:

| What Ombi fetches | From |
| --- | --- |
| Its news and its list of films for the season | `raw.githubusercontent.com` |
| Its themes, and whether a newer Ombi is out where somebody asks | `api.github.com` |
| Artwork | `webservice.fanart.tv` |
| Series, where they are asked for over its older API | `api.tvmaze.com` |
| Artists, albums and their covers | `musicbrainz.org`, `coverartarchive.org` |
| Ratings | `www.rottentomatoes.com` |

## What is here

| Path | What it is |
| --- | --- |
| `plugin.toml` | The plugin's manifest |
| `Cargo.toml`, `src/` | The adapter, built on `lemonfiber-adapter-kit` |
| `Dockerfile` | The adapter's image |
| `recordings/` | What the pinned Ombi answered each proof |
| `targets.toml` | The lemonfiber its checks run against, and the core the adapter is built on |
| `proofs.json` | What those checks said, committed |
| `status.toml` | The requirements this repository holds |

## Checks

The plugin verdict is one job of spec's
[`first-party-plugin`](https://github.com/lemonfiber/spec/blob/main/.github/workflows/first-party-plugin.yml)
workflow: the manifest as the lemonfiber `targets.toml` names reads it, every proof
against its recording, and every pinned digest. `rust.yml` holds the adapter to its
format, lints, tests, every line covered and its dependency policy. This repository
holds no Python of its own. `just ci` runs the gates that need nothing but this tree.

## Licence

The adapter and the data in this repository are under the licence in `LICENSE`. Ombi
itself is under the GNU General Public License v2.0 and is not distributed here: this
repository names an image, it does not contain one.
